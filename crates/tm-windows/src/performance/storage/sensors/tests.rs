use super::*;
use crate::performance::diagnostics::DiskTemperature;

fn values(source: &'static str, entries: &[(u16, i16)]) -> DiskTemperatures {
    entries
        .iter()
        .map(|&(i, celsius)| (i, DiskTemperature { celsius, source }))
        .collect()
}
fn log(entries: &[(u16, i16)]) -> Option<Smart> {
    Some(Smart {
        source: "SMART",
        sampled: Instant::now(),
        warning: Some(false),
        temperatures: values("SMART", entries),
        values: vec![],
        attributes: vec![],
    })
}
fn current(m: &Measurement, now: Instant) -> Diagnostics {
    let mut d = Diagnostics::default();
    m.describe(&mut d, now);
    d
}
#[test]
fn hdd_with_a_good_smart_temperature_also_reads_the_drivers_extra_sensors() {
    let mut m = Measurement::default();
    let path = Transport::identify(BusTypeSata, &Interface::Other);
    m.refresh(
        path,
        false,
        || log(&[(0, 36)]),
        |id| {
            assert_eq!(id, StorageDeviceTemperatureProperty);
            values("HDD", &[(1, 36), (3, 40)])
        },
    );
    let d = current(&m, Instant::now());
    assert!(d.smart.is_some());
    assert_eq!(
        d.disk_temperatures.keys().copied().collect::<Vec<_>>(),
        [0, 1, 3]
    );
    assert_eq!(d.disk_temperatures[&0].source, "SMART");
    assert_eq!(d.disk_temperatures[&3].source, "HDD");
    m.refresh(
        path,
        true,
        || panic!("must not wake disk"),
        |_| panic!("must not wake disk"),
    );
    let sleeping = current(&m, Instant::now());
    assert!(sleeping.disk_temperatures.is_empty() && sleeping.smart.is_none());
    assert!(sleeping.smart_note.unwrap().contains("спит"));
    m.refresh(path, false, || None, |_| values("HDD", &[(3, 41)]));
    let awake = current(&m, Instant::now());
    assert_eq!(awake.disk_temperatures, values("HDD", &[(3, 41)]));
    assert!(awake.smart.is_none());
}
#[test]
fn sparse_nvme_windows_and_controller_readings_merge_by_index_and_age_independently() {
    let mut m = Measurement::default();
    let path = Transport::Nvme {
        local_controller: true,
    };
    m.refresh(
        path,
        false,
        || log(&[(0, 46), (1, 46), (2, 50)]),
        |id| {
            if id == StorageDeviceTemperatureProperty {
                values("disk", &[(0, 46), (1, 46)])
            } else {
                values("adapter", &[(0, 45), (2, 49), (7, 51)])
            }
        },
    );
    let at = Instant::now();
    let d = current(&m, at);
    assert_eq!(d.disk_temperatures.len(), 4);
    assert_eq!(d.disk_temperatures[&1].source, "disk");
    assert_eq!(
        d.disk_temperatures[&2],
        DiskTemperature {
            celsius: 50,
            source: "SMART"
        }
    );
    assert_eq!(d.disk_temperatures[&7].source, "adapter");
    assert_eq!(
        current(&m, at + Duration::from_secs(11)).disk_temperatures[&1].source,
        "SMART"
    );
    // Refreshing the fast path must not renew a missing channel from the slower log.
    m.sampled = Some(at + Duration::from_secs(60));
    m.windows = values("disk", &[(1, 43)]);
    let old = current(&m, at + Duration::from_secs(61));
    assert_eq!(old.disk_temperatures, m.windows);
    assert!(old.smart.is_some()); // Older counters still usable, their temperatures are not.
    let expired = current(&m, at + Duration::from_secs(100));
    assert!(expired.disk_temperatures.is_empty() && expired.smart.is_none());
}
#[test]
fn sata_backoff_retries_and_shared_controllers_never_supply_an_adapter_temperature() {
    let mut m = Measurement::default();
    let path = Transport::Ata;
    m.refresh(path, false, || log(&[(0, 35)]), |_| Default::default());
    assert!(m.retry_property.is_some());
    m.sampled = None;
    m.refresh(
        path,
        false,
        || panic!("cached SMART"),
        |_| panic!("unsupported property in backoff"),
    );
    m.sampled = None;
    m.retry_property = Some(Instant::now());
    m.refresh(
        path,
        false,
        || panic!("cached SMART"),
        |_| values("reconnected driver", &[(2, 41)]),
    );
    assert!(m.retry_property.is_none());
    assert_eq!(
        current(&m, Instant::now()).disk_temperatures[&2].celsius,
        41
    );
    for path in [
        Transport::Usb,
        Transport::Scsi,
        Transport::Nvme {
            local_controller: false,
        },
    ] {
        let mut m = Measurement::default();
        m.refresh(
            path,
            false,
            || None,
            |id| {
                assert_eq!(id, StorageDeviceTemperatureProperty);
                values("disk", &[(4, 44)])
            },
        );
        let d = current(&m, Instant::now());
        assert!(d.smart.is_none() && d.smart_note.is_some());
        assert_eq!(d.disk_temperatures, values("disk", &[(4, 44)]));
    }
}
