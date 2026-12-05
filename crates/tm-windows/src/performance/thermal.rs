mod hwinfo;
mod publisher;
mod vendors;
use super::{Kind, Resource, Unit, pdh::Values};
use crate::installation::program_files;
pub(super) use publisher::Reader;
pub(super) use vendors::Drivers;
pub(super) use vendors::system_library;

pub(super) fn processor(r: &mut Resource, precise: Values, mut zones: Values) {
    for (id, t) in precise {
        if (1731.5..=4731.5).contains(&t) {
            zones.insert(id, t / 10.);
        }
    }
    for (id, k) in zones {
        if !id.is_empty() && !id.eq_ignore_ascii_case("_Total") && (173.15..=473.15).contains(&k) {
            let label = format!(
                "Термозона ACPI · {}",
                id.strip_prefix(r"\_TZ.").unwrap_or(&id)
            );
            let c = k - 273.15;
            r.add(&label, Unit::Celsius.format(Some(c)));
            r.diagnostics.sensor(
                &format!("acpi-zone-{id}"),
                &label,
                Unit::Celsius,
                c,
                "Windows · ACPI",
            );
        }
    }
}
fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b.split(|c| *c == 0).next().unwrap_or_default())
        .trim()
        .into()
}
fn driver_load_fallback(r: &mut Resource) {
    if let Some(sensor) = r.diagnostics.get("gpu-activity")
        && let Some(busy) = r
            .series
            .iter_mut()
            .find(|s| s.key == "busy" && s.value.is_none())
    {
        busy.value = sensor.series.value;
        busy.label = format!("Загрузка · {}", sensor.source);
    }
}
pub(super) fn extend(
    resources: &mut [Resource],
    drivers: &mut Drivers,
    reader: &mut Reader,
    hwinfo_fallback: bool,
) {
    for r in resources.iter_mut().filter(|r| r.kind == Kind::Gpu) {
        drivers.sample(r);
        driver_load_fallback(r);
    }
    reader.sample(resources);
    if hwinfo_fallback {
        hwinfo::sample(resources);
    }
    for r in resources
        .iter_mut()
        .filter(|r| matches!(r.kind, Kind::Cpu | Kind::Gpu | Kind::Npu))
    {
        let v = if r.kind == Kind::Cpu {
            r.diagnostics
                .sensors
                .iter()
                .filter(|s| {
                    s.series.key.starts_with("cpu-")
                        && ["-temp", "-tdie"].iter().any(|x| s.series.key.ends_with(x))
                })
                .filter_map(|s| s.series.value)
                .reduce(f64::max)
        } else {
            r.diagnostics.get("gpu-temp").and_then(|s| s.series.value)
        };
        if let Some((_, s)) = r.details.iter_mut().find(|(k, _)| k == "Температура") {
            *s = Unit::Celsius.format(v)
        } else {
            r.add("Температура", Unit::Celsius.format(v))
        }
        if r.kind == Kind::Gpu {
            // An engine reading is still useful if the driver doesn't expose a Vcore rail.
            let no_core = r.diagnostics.get("gpu-core-v").is_none();
            r.details.extend(
                r.diagnostics
                    .sensors
                    .iter()
                    .filter(|s| {
                        (no_core
                            && s.series.key.starts_with("gpu-wddm-")
                            && s.series.unit == Unit::Volts)
                            || s.series.key.starts_with("gpu-temp-physical-")
                    })
                    .map(|s| (s.series.label.clone(), s.series.unit.format(s.series.value))),
            );
            for (key, label, unit) in [
                ("gpu-hotspot", "Hotspot GPU", Unit::Celsius),
                ("gpu-core-v", "Напряжение ядра GPU", Unit::Volts),
            ] {
                r.add(
                    label,
                    unit.format(r.diagnostics.get(key).and_then(|s| s.series.value)),
                );
            }
            let mut inputs = r.diagnostics.connector_inputs().peekable();
            if inputs.peek().is_some() {
                r.details.extend(
                    inputs.map(|s| (s.series.label.clone(), Unit::Volts.format(s.series.value))),
                );
            } else {
                r.details.push((
                    "Напряжение разъёма питания".into(),
                    if r.diagnostics.known_integrated_gpu() {
                        "Не применимо · встроенная графика".into()
                    } else {
                        Unit::Volts.format(None)
                    },
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn acpi_is_chartable_but_not_a_cpu_package_sensor() {
        let mut cpu = Resource::new("cpu", "", "", Kind::Cpu);
        processor(
            &mut cpu,
            [(r"\_TZ.THRM".into(), 3482.)].into_iter().collect(),
            [(r"\_TZ.THRM".into(), 347.)].into_iter().collect(),
        );
        let s = cpu.diagnostics.get(r"acpi-zone-\_TZ.THRM").unwrap();
        assert_eq!(s.series.label, "Термозона ACPI · THRM");
        assert_eq!(s.source, "Windows · ACPI");
        assert_eq!(s.series.unit.format(s.series.value), "75,1 °C");
        assert!(
            !cpu.diagnostics
                .sensors
                .iter()
                .any(|s| s.series.key.starts_with("cpu-"))
        );
    }
    #[test]
    fn driver_activity_only_replaces_missing_windows_load() {
        let mut gpu = Resource::new("gpu", "", "", Kind::Gpu);
        gpu.series.push(super::super::Series::new(
            "busy",
            "Загрузка",
            Unit::Percent,
            None,
            Some(100.),
        ));
        let d = &mut gpu.diagnostics;
        for invalid in [f64::NAN, -1., 101.] {
            d.sensor("gpu-activity", "", Unit::Percent, invalid, "AMD ADLX");
        }
        d.sensor("gpu-memory-activity", "", Unit::Percent, 98., "AMD ADL");
        driver_load_fallback(&mut gpu);
        assert!(gpu.series[0].value.is_none());
        gpu.diagnostics
            .sensor("gpu-activity", "", Unit::Percent, 31., "AMD ADLX");
        gpu.diagnostics
            .sensor("gpu-activity", "", Unit::Percent, 65., "AMD ADL");
        gpu.series[0].value = Some(0.);
        driver_load_fallback(&mut gpu);
        assert_eq!(gpu.series[0].value, Some(0.));
        assert_eq!(gpu.series[0].label, "Загрузка");
        gpu.series[0].value = None;
        driver_load_fallback(&mut gpu);
        assert_eq!(gpu.series[0].value, Some(31.));
        assert!(gpu.series[0].label.contains("AMD ADLX"));
    }
}
