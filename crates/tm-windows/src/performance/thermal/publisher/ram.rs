use super::{Channel, Frame, Kind, Resource, Unit};
use crate::performance::memory::{
    PMIC_SOURCE, PRIMARY_TIMINGS, SECONDARY_TIMINGS, SMU_SOURCE, UMC_SOURCE,
};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

pub(super) fn native(owner: &str) -> bool {
    matches!(owner, "smu" | "umc" | "pmic5100")
}

fn physical_spd(s: &str) -> bool {
    let Some((bus, address)) = s.strip_prefix("SPD ").and_then(|v| v.split_once(" / 0x5")) else {
        return false;
    };
    matches!(bus.as_bytes(), [b'1'..=b'8']) && matches!(address.as_bytes(), [b'0'..=b'7'])
}

pub(super) fn publish(rs: &mut [Resource], f: &Frame, now: u64) {
    publish_channels(rs, f, now, false);
}
pub(super) fn controller(rs: &mut [Resource], f: &Frame, now: u64) {
    publish_channels(rs, f, now, true);
}
fn publish_channels(rs: &mut [Resource], f: &Frame, now: u64, controller_only: bool) {
    let mut memory = rs.iter_mut().filter(|r| r.kind == Kind::Memory);
    let Some(r) = memory.next() else { return };
    if memory.next().is_some() {
        return;
    }
    let d = &mut r.diagnostics;
    if !controller_only {
        d.last_memory = None;
        d.memory_live_until = None;
        d.controller_live_until = None;
        d.sensors
            .retain(|s| !matches!(s.source, UMC_SOURCE | SMU_SOURCE | PMIC_SOURCE));
    }
    let stamp = f.memory_sample_ms.unwrap_or(f.stamp);
    let Some(age) = now.checked_sub(stamp) else {
        return;
    };
    if f.mode != "driver" || stamp == 0 || stamp > f.stamp {
        return;
    }
    let mut readings = crate::performance::diagnostics::Diagnostics::default();
    let mut unique = BTreeMap::new();
    for c in f
        .channels
        .iter()
        .filter(|c| native(&c.owner) && !(controller_only && c.owner == "pmic5100"))
    {
        // v0.12.0 supplied only the six trained fields and timestamped its whole publication.
        if f.memory_sample_ms.is_none()
            && !(c.owner == "umc" && PRIMARY_TIMINGS.contains(&c.key.as_str()))
            || c.device.len() > 24
            || c.key.len() > 8
        {
            continue;
        }
        unique
            .entry((&c.owner, &c.device, &c.key))
            .and_modify(|v| *v = None)
            .or_insert(Some(c));
    }
    for c in unique.into_values().flatten() {
        if let Some((key, label, unit, source)) = reading(c) {
            readings.sensor(&key, &label, unit, c.value, source);
        }
    }
    if readings.sensors.is_empty() {
        return;
    }
    if age > 10_000 {
        if controller_only {
            return;
        }
        d.last_memory = Some(crate::performance::diagnostics::MemoryReading {
            sampled_ms: stamp,
            sensors: readings.sensors,
        });
    } else {
        let until = Some(Instant::now() + Duration::from_millis(10_000 - age));
        if controller_only {
            if d.memory_live_until > until
                && d.sensors
                    .iter()
                    .any(|s| matches!(s.source, UMC_SOURCE | SMU_SOURCE))
            {
                return;
            }
            d.sensors
                .retain(|s| !matches!(s.source, UMC_SOURCE | SMU_SOURCE));
            d.controller_live_until = until;
        } else {
            d.memory_live_until = until;
        }
        d.sensors.extend(readings.sensors);
    }
}

fn reading(c: &Channel) -> Option<(String, String, Unit, &'static str)> {
    let k = c.key.as_str();
    let (unit, source, key, label) = match (c.owner.as_str(), c.unit.as_str()) {
        ("umc", "cycles")
            if matches!(&*c.device, "A" | "B")
                && (PRIMARY_TIMINGS.contains(&k) || SECONDARY_TIMINGS.contains(&k))
                && c.value.fract() == 0.
                && (1.0..=if k == "tREFI" { 65535. } else { 10000. }).contains(&c.value) =>
        {
            (
                Unit::Cycles,
                UMC_SOURCE,
                format!("timing-umc-{}-{k}", c.device),
                format!("{k} · канал {}", c.device),
            )
        }
        ("smu", "MHz")
            if c.device == "0"
                && matches!(k, "MCLK" | "UCLK" | "FCLK")
                && (50.0..=10000.).contains(&c.value) =>
        {
            (Unit::Mhz, SMU_SOURCE, format!("ram-smu-{k}"), k.into())
        }
        ("smu", "V") if c.device == "0" && k == "VSOC" && (0.2..=2.5).contains(&c.value) => (
            Unit::Volts,
            SMU_SOURCE,
            "ram-smu-VSOC".into(),
            "VDDCR_SOC".into(),
        ),
        ("pmic5100", "V")
            if physical_spd(&c.device)
                && matches!(k, "VDD" | "VDDQ" | "VPP")
                && (0.3..=2.6).contains(&c.value) =>
        {
            (
                Unit::Volts,
                PMIC_SOURCE,
                format!("ram-pmic-{}-{k}", c.device),
                format!("{k} · {}", c.device),
            )
        }
        _ => return None,
    };
    Some((key, label, unit, source))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::performance::thermal::publisher::{Reader, parse};
    use serde_json::{Value, json};

    fn frame() -> Value {
        let channel = |owner, device, key, unit, value: f64| json!({"owner":owner,"device":device,"key":key,"unit":unit,"name":"","value":value});
        json!({"version":1,"stamp":20_000,"memory_sample_ms":19_999,"inventory_stamp":19_000,"mode":"driver","memory":"unavailable","spd":[],
        "channels":[
            channel("smu","0","MCLK","MHz",3000.),channel("smu","0","UCLK","MHz",1500.),channel("smu","0","FCLK","MHz",2000.),
            channel("smu","0","VSOC","V",1.125),channel("umc","B","tREFI","cycles",65535.),
            channel("pmic5100","SPD 1 / 0x50","VDD","V",1.2),channel("pmic5100","SPD 2 / 0x50","VDD","V",1.35),
            channel("firmware","","tRFC","cycles",480.),
            channel("umc","B","tFAW","cycles",18.5), channel("pmic5100","UEFI DIMM 0","VDDQ","V",1.1),
            channel("smu","1","MCLK","MHz",3400.), channel("smu","0","MCLK","MT/s",6000.),
            channel("pmic5100","SPD 1 / 0x50","VPP","V",3.8), channel("umc","C","tRFC","cycles",300.)
        ]})
    }
    fn sample(value: &Value) -> Resource {
        let f = parse(&serde_json::to_vec(value).unwrap(), 20_001).unwrap();
        let mut rs = [
            Resource::new("ram", "", "", Kind::Memory),
            Resource::new("cpu", "", "", Kind::Cpu),
        ];
        Reader::default().service_frame(&mut rs, f, 20_001);
        assert!(rs[1].diagnostics.sensors.is_empty());
        rs.into_iter().next().unwrap()
    }
    #[test]
    fn stalled_general_feed_preserves_last_sample_but_only_new_controller_data_is_live() {
        let bytes = serde_json::to_vec(&frame()).unwrap();
        let mut rs = [Resource::new("ram", "", "", Kind::Memory)];
        Reader::default().general_publication(&mut rs, &bytes, 100_000);
        let d = &rs[0].diagnostics;
        assert!(d.memory_live_until.is_none() && d.get("ram-smu-UCLK").is_none());
        let old = d.last_memory.as_ref().unwrap();
        assert_eq!(old.sampled_ms, 19_999);
        assert!(old.sensors.iter().any(|s| s.series.key == "ram-smu-UCLK"));
        let mut newer = frame();
        newer["stamp"] = json!(100_000);
        newer["memory_sample_ms"] = json!(99_990);
        controller(
            &mut rs,
            &parse(&serde_json::to_vec(&newer).unwrap(), 100_000).unwrap(),
            100_000,
        );
        let d = &rs[0].diagnostics;
        assert!(d.get("ram-smu-UCLK").is_some() && d.controller_live_until.is_some());
        assert!(d.memory_live_until.is_none() && d.get("ram-pmic-SPD 1 / 0x50-VDD").is_none());
    }
    #[test]
    fn live_rails_and_timings_require_unambiguous_owner_units_and_values() {
        let mut f = frame();
        let bad_units = f["channels"].as_array_mut().unwrap().remove(11);
        let r = sample(&f);
        assert_eq!(r.diagnostics.sensors.len(), 8);
        for (key, v, src) in [
            ("ram-smu-MCLK", 3000., SMU_SOURCE),
            ("ram-smu-UCLK", 1500., SMU_SOURCE),
            ("ram-smu-FCLK", 2000., SMU_SOURCE),
            ("ram-smu-VSOC", 1.125, SMU_SOURCE),
            ("timing-umc-B-tREFI", 65535., UMC_SOURCE),
            ("ram-pmic-SPD 1 / 0x50-VDD", 1.2, PMIC_SOURCE),
            ("ram-pmic-SPD 2 / 0x50-VDD", 1.35, PMIC_SOURCE),
            ("bios-tRFC", 480., "TM · AMD UEFI"),
        ] {
            let s = r.diagnostics.get(key).unwrap();
            assert_eq!((s.series.value, s.source), (Some(v), src));
        }
        f["channels"].as_array_mut().unwrap().push(bad_units);
        assert!(sample(&f).diagnostics.get("ram-smu-MCLK").is_none());
        f["channels"].as_array_mut().unwrap().remove(0);
        assert!(sample(&f).diagnostics.get("ram-smu-MCLK").is_none());
    }
    #[test]
    fn fresh_publication_cannot_refresh_old_measurements_or_upgrade_a_legacy_source() {
        let mut f = frame();
        for age in [Some(0), Some(10_000), Some(20_001), None] {
            if let Some(ms) = age {
                f["memory_sample_ms"] = json!(ms);
            } else {
                f.as_object_mut().unwrap().remove("memory_sample_ms");
            }
            let r = sample(&f);
            assert_eq!(r.diagnostics.sensors.len(), 1);
            assert!(r.diagnostics.get("bios-tRFC").is_some());
        }
        f["memory_sample_ms"] = json!(19_999);
        for mode in ["driver-missing", "unavailable", "user"] {
            f["mode"] = json!(mode);
            assert!(
                sample(&f)
                    .diagnostics
                    .sensors
                    .iter()
                    .all(|s| s.source == "TM · AMD UEFI")
            );
        }
    }
}
