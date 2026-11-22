use std::{
    collections::BTreeMap,
    io,
    time::{SystemTime, UNIX_EPOCH},
};
use windows::{
    Foundation::DateTime,
    Networking::Connectivity::{
        ConnectionProfile, NetworkInformation, NetworkUsageStates, TriStates,
    },
};

#[link(name = "runtimeobject")]
unsafe extern "system" {
    fn RoInitialize(init_type: i32) -> i32;
    fn RoUninitialize();
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe {
            RoUninitialize();
        }
    }
}

#[derive(Debug)]
pub struct Traffic {
    pub name: String,
    pub id: String,
    pub received: u64,
    pub sent: u64,
}
#[derive(Debug)]
pub struct Report {
    pub rows: Vec<Traffic>,
    pub profiles: u32,
    pub warnings: Vec<String>,
}

fn read_profile(
    profile: &ConnectionProfile,
    start: DateTime,
    end: DateTime,
) -> windows::core::Result<Vec<Traffic>> {
    let states = NetworkUsageStates {
        Roaming: TriStates::DoNotCare,
        Shared: TriStates::DoNotCare,
    };
    let usage = profile
        .GetAttributedNetworkUsageAsync(start, end, states)?
        .join()?;
    let mut rows = Vec::new();
    for i in 0..usage.Size()? {
        let row = usage.GetAt(i)?;
        let id = row.AttributionId()?.to_string();
        let name = row
            .AttributionName()
            .map(|s| s.to_string())
            .unwrap_or_default();
        rows.push(Traffic {
            name: if name.is_empty() { id.clone() } else { name },
            id,
            received: row.BytesReceived()?,
            sent: row.BytesSent()?,
        });
    }
    Ok(rows)
}

pub fn last_30_days() -> io::Result<Report> {
    // Initialize Windows Runtime on the management worker and balance successful calls.
    let hr = unsafe { RoInitialize(1) }; // RO_INIT_MULTITHREADED
    if hr < 0 {
        return Err(io::Error::other(windows::core::Error::from_hresult(
            windows::core::HRESULT(hr),
        )));
    }
    let _apartment = Apartment;
    let ticks = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_nanos()
        / 100
        + 116_444_736_000_000_000;
    let end = DateTime {
        UniversalTime: ticks as i64,
    };
    let start = DateTime {
        UniversalTime: end.UniversalTime - 30 * 24 * 3600 * 10_000_000,
    };
    let profiles = NetworkInformation::GetConnectionProfiles().map_err(io::Error::other)?;
    let count = profiles.Size().map_err(io::Error::other)?;
    let mut warnings = Vec::new();
    let mut totals = BTreeMap::<String, Traffic>::new();
    let mut successes = 0;
    for i in 0..count {
        let profile = profiles.GetAt(i).map_err(io::Error::other)?;
        match read_profile(&profile, start, end) {
            Ok(rows) => {
                successes += 1;
                for row in rows {
                    totals
                        .entry(row.id.clone())
                        .and_modify(|v| {
                            v.sent = v.sent.saturating_add(row.sent);
                            v.received = v.received.saturating_add(row.received);
                        })
                        .or_insert(row);
                }
            }
            Err(e) => {
                let name = profile
                    .ProfileName()
                    .map(|n| n.to_string())
                    .unwrap_or_else(|_| format!("Профиль {}", i + 1));
                warnings.push(format!("{name}: {e}"));
            }
        }
    }
    Ok(Report {
        rows: totals.into_values().collect(),
        profiles: successes,
        warnings,
    })
}
