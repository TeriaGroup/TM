use super::{Deserialize, Frame, Kind, Resource, Unit};
use crate::performance::hotspot::{DieSample, DieState};

#[derive(Deserialize)]
pub(super) struct Packet {
    device: String,
    state: String,
    error: i32,
    pub(super) sampled_ms: u64,
    points: Vec<Option<f64>>,
}
fn failure(state: &str) -> DieState {
    match state {
        "no-valid-points" => DieState::NoValidPoints,
        "no-matching-board" => DieState::NoMatchingBoard,
        "short-read" => DieState::ShortRead,
        "unsupported" => DieState::Unsupported,
        "access-denied" => DieState::AccessDenied,
        "device-lost" => DieState::DeviceLost,
        "read-failed" => DieState::ReadFailed,
        "client-missing" => DieState::ClientMissing,
        "client-incompatible" => DieState::ClientIncompatible,
        "module-invalid" => DieState::ModuleInvalid,
        "module-rejected" => DieState::ModuleRejected,
        "open-failed" => DieState::OpenFailed,
        _ => DieState::Invalid,
    }
}
fn read(f: &Frame, id: Option<&str>, now: u64) -> DieSample {
    if f.mode == "driver-missing" {
        return DieSample::empty(DieState::DriverUnavailable);
    }
    if !matches!(f.mode.as_str(), "driver" | "unavailable") {
        return DieSample::empty(DieState::Invalid);
    }
    if f.nvidia.as_deref() != Some("ready") {
        let mut d = DieSample::empty(match f.nvidia.as_deref() {
            Some("unavailable") | None => DieState::OpenFailed,
            Some(s) => failure(s),
        });
        d.win32 = (f.nvidia_error > 0).then_some(f.nvidia_error);
        return d;
    }
    let Some(id) = id.filter(|s| !s.is_empty()) else {
        return DieSample::empty(DieState::NoMatchingBoard);
    };
    let Some(packets) = &f.hotspots else {
        return legacy(f, id);
    };
    let mut matches = packets
        .iter()
        .filter(|p| p.device.len() <= 512 && p.device.eq_ignore_ascii_case(id));
    let Some(p) = matches.next() else {
        return DieSample::empty(DieState::NoMatchingBoard);
    };
    if matches.next().is_some() {
        return DieSample::empty(DieState::Ambiguous);
    }
    if p.sampled_ms == 0
        || p.sampled_ms > f.stamp
        || !now
            .checked_sub(p.sampled_ms)
            .is_some_and(|age| age <= 10_000)
    {
        return DieSample::empty(DieState::Stale);
    }
    let mut d = DieSample::empty(failure(&p.state));
    d.win32 = (p.error > 0).then_some(p.error);
    d.sampled_ms = Some(p.sampled_ms);
    if !matches!(p.state.as_str(), "measured" | "no-primary") {
        return d;
    }
    let Ok(points) = <[Option<f64>; 6]>::try_from(p.points.as_slice()) else {
        return d;
    };
    if p.error == 0
        && points.iter().flatten().all(|c| (0.0..=200.).contains(c))
        && points.iter().any(Option::is_some)
    {
        if p.state == "measured" && points[0].is_some() {
            d.state = DieState::Measured;
            d.points_c = points;
        } else if p.state == "no-primary" && points[0].is_none() {
            d.state = DieState::NoPrimary;
            d.points_c = points;
        }
    }
    d
}
fn legacy(f: &Frame, id: &str) -> DieSample {
    let mut d = DieSample::empty(DieState::Legacy);
    match f
        .nvidia_probed
        .iter()
        .filter(|s| s.eq_ignore_ascii_case(id))
        .count()
    {
        0 => return DieSample::empty(DieState::NoMatchingBoard),
        1 => (),
        _ => return DieSample::empty(DieState::Ambiguous),
    }
    // 0.7 called the aggregate "hotspot"; only die-1 is the documented primary channel.
    for c in f.channels.iter().filter(|c| {
        c.owner == "nvidia-thermal" && c.device.eq_ignore_ascii_case(id) && c.unit == "C"
    }) {
        let [b'd', b'i', b'e', b'-', n @ b'1'..=b'6'] = c.key.as_bytes() else {
            continue;
        };
        if (0.0..=200.).contains(&c.value)
            && d.points_c[(n - b'1') as usize].replace(c.value).is_some()
        {
            return DieSample::empty(DieState::Ambiguous);
        }
    }
    d
}
pub(super) fn eligible(r: &Resource) -> bool {
    r.kind == Kind::Gpu && !r.diagnostics.linked_gpu && r.diagnostics.vendor == Some(0x10de)
}
pub(super) fn needs_sample(r: &Resource) -> bool {
    eligible(r)
        && r.diagnostics.die_probe.as_ref().is_none_or(|d| {
            // Keep a current board response (including "no primary") and readings
            // from pre-timestamp publishers together rather than mixing two polls.
            d.sampled_ms.is_none() && d.maximum().is_none()
        })
}
pub(super) fn apply_to(rs: &mut [Resource], f: &Frame, now: u64, accepts: fn(&Resource) -> bool) {
    for i in 0..rs.len() {
        let r = &rs[i];
        if !accepts(r) {
            continue;
        }
        let id = r.diagnostics.pnp.as_deref();
        let duplicate = id.is_some_and(|id| {
            rs.iter().enumerate().any(|(j, other)| {
                j != i
                    && other.kind == Kind::Gpu
                    && other
                        .diagnostics
                        .pnp
                        .as_deref()
                        .is_some_and(|s| s.eq_ignore_ascii_case(id))
            })
        });
        let die = if duplicate {
            DieSample::empty(DieState::Ambiguous)
        } else {
            read(f, id, now)
        };
        let d = &mut rs[i].diagnostics;
        const SRC: &str = "TM · NVIDIA / PawnIO";
        if let Some(primary) = die.points_c[0] {
            d.sensor(
                "gpu-hotspot",
                "Hotspot GPU · канал 0",
                Unit::Celsius,
                primary,
                SRC,
            );
        }
        if let Some(max) = die.maximum() {
            d.sensor(
                "gpu-die-max",
                "Кристалл · максимум доступных термоточек",
                Unit::Celsius,
                max,
                SRC,
            );
            for (j, c) in die.points_c.iter().enumerate() {
                if let Some(c) = c {
                    d.sensor(
                        &format!("gpu-die-temp-{}", j + 1),
                        &format!("Кристалл · канал {j}"),
                        Unit::Celsius,
                        *c,
                        SRC,
                    );
                }
            }
        }
        d.gpu_thermal_note = die.state.label();
        d.die_probe = Some(die);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    fn packet() -> Value {
        json!({"device":"PCI-A","sampled_ms":20_000,"error":0,"state":"measured","points":[60.5,null,65.0,null,null,null]})
    }
    fn frame(boards: Vec<Value>) -> Frame {
        serde_json::from_value(json!({"version":1,"stamp":20_001,"mode":"driver","memory":"unavailable","nvidia":"ready","hotspots":boards,
            "channels":[{"owner":"nvidia-thermal","key":"hotspot","device":"PCI-A","name":"","unit":"C","value":99}],"spd":[]})).unwrap()
    }
    #[test]
    fn per_board_failures_never_publish_malformed_stale_or_secondary_samples_as_hotspot() {
        for (field, value, state) in [
            ("sampled_ms", json!(1), DieState::Stale),
            ("sampled_ms", json!(20_100), DieState::Stale),
            ("error", json!(5), DieState::Invalid),
            ("points", json!([55]), DieState::Invalid),
            (
                "points",
                json!([255, null, null, null, null, null]),
                DieState::Invalid,
            ),
            (
                "points",
                json!([null, 64, null, null, null, null]),
                DieState::Invalid,
            ),
            ("state", json!("access-denied"), DieState::AccessDenied),
            ("device", json!("PCI-B"), DieState::NoMatchingBoard),
        ] {
            let mut p = packet();
            p[field] = value;
            let sample = read(&frame(vec![p]), Some("pci-a"), 20_002);
            assert_eq!(sample.state, state);
            assert!(sample.maximum().is_none());
        }
        assert_eq!(
            read(&frame(vec![packet(), packet()]), Some("pci-a"), 20_002).state,
            DieState::Ambiguous
        );
    }
    #[test]
    fn a_native_zero_keeps_its_source_and_duplicate_resource_identity_cannot_claim_the_probe() {
        let gpu = |key| {
            let mut r = Resource::new(key, "", "same model", Kind::Gpu);
            r.diagnostics.pnp = Some("PCI-A".into());
            r.diagnostics.vendor = Some(0x10de);
            r
        };
        let mut rs = [gpu("A")];
        let f = frame(vec![packet()]);
        rs[0]
            .diagnostics
            .sensor("gpu-hotspot", "native", Unit::Celsius, 0., "native");
        apply_to(&mut rs, &f, 20_002, eligible);
        let d = &rs[0].diagnostics;
        assert_eq!(
            d.get("gpu-hotspot").map(|s| (s.series.value, s.source)),
            Some((Some(0.), "native"))
        );
        assert_eq!(d.die_probe.as_ref().unwrap().points_c[0], Some(60.5));
        assert_eq!(d.get("gpu-die-max").unwrap().series.value, Some(65.0));
        let mut duplicate = [gpu("A"), gpu("B")];
        apply_to(&mut duplicate, &f, 20_002, eligible);
        assert!(
            duplicate
                .iter()
                .all(
                    |r| r.diagnostics.die_probe.as_ref().unwrap().state == DieState::Ambiguous
                        && r.diagnostics.sensors.is_empty()
                )
        );
    }
}
