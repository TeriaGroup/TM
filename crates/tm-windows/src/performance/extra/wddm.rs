//! Windows' vendor-neutral telemetry: Voltage belongs to an engine, Temperature to a
//! physical adapter. Neither is a connector voltage or the hottest point on the die.
use super::Kmt;
use crate::performance::{Kind, Resource, Unit};
use windows::{Wdk::Graphics::Direct3D::*, Win32::Foundation::LUID};

#[derive(Default)]
pub(super) struct Topology {
    pub(super) linked: bool,
    engines: Vec<Vec<&'static str>>,
}
fn engine_count(luid: LUID, physical: u32, linked: bool) -> u32 {
    let mut s = D3DKMT_QUERYSTATISTICS {
        AdapterLuid: luid,
        Type: if linked {
            D3DKMT_QUERYSTATISTICS_ADAPTER2
        } else {
            D3DKMT_QUERYSTATISTICS_ADAPTER
        },
        ..Default::default()
    };
    if linked {
        s.Anonymous.QueryAdapter2 = D3DKMT_QUERYSTATISTICS_QUERY_ADAPTER2 {
            PhysicalAdapterIndex: physical as u16,
        };
    }
    if unsafe { D3DKMTQueryStatistics(&raw mut s) }.is_ok() {
        unsafe { s.QueryResult.AdapterInformation.NodeCount }
    } else {
        0
    }
}
impl Topology {
    pub(super) fn read(kmt: &Kmt, luid: LUID) -> Self {
        let count = kmt
            .query::<D3DKMT_PHYSICAL_ADAPTER_COUNT>(KMTQAITYPE_PHYSICALADAPTERCOUNT)
            .map(|c| c.Count);
        let mut t = Self {
            linked: count.is_some_and(|n| n > 1),
            engines: Vec::new(),
        };
        let Some(count) = count else {
            t.engines.push(vec![]); // Preserve the legacy adapter temperature; no speculative engine scan.
            return t;
        };
        if !(1..=32).contains(&count) {
            return t;
        }
        for p in 0..count {
            let n = engine_count(luid, p, t.linked).min(64).min(256 / count);
            t.engines.push(
                (0..n)
                    .map(|node| {
                        let mut meta = D3DKMT_NODEMETADATA {
                            NodeOrdinalAndAdapterIndex: (p << 16) | node,
                            ..Default::default()
                        };
                        if !kmt.query_into(KMTQAITYPE_NODEMETADATA, &mut meta) {
                            return "GPU";
                        }
                        let kind = meta.NodeData.EngineType;
                        match kind {
                            DXGK_ENGINE_TYPE_3D => "3D",
                            DXGK_ENGINE_TYPE_COPY => "копирование",
                            DXGK_ENGINE_TYPE_VIDEO_DECODE => "декодирование",
                            DXGK_ENGINE_TYPE_VIDEO_ENCODE => "кодирование",
                            DXGK_ENGINE_TYPE_VIDEO_PROCESSING => "обработка видео",
                            _ => "GPU",
                        }
                    })
                    .collect(),
            );
        }
        t
    }
    pub(super) fn sample(&self, kmt: &Kmt, r: &mut Resource) {
        r.diagnostics.linked_gpu = self.linked;
        for (p, engines) in self.engines.iter().enumerate() {
            let physical = p as u32;
            let mut board = D3DKMT_ADAPTER_PERFDATA {
                PhysicalAdapterIndex: physical,
                ..Default::default()
            };
            if kmt.query_into(KMTQAITYPE_ADAPTERPERFDATA, &mut board) {
                publish_adapter(r, physical, self.linked, &board);
            }
            if r.kind == Kind::Gpu {
                for (i, name) in engines.iter().enumerate() {
                    let mut d = D3DKMT_NODE_PERFDATA {
                        NodeOrdinal: i as u32,
                        PhysicalAdapterIndex: physical,
                        ..Default::default()
                    };
                    if kmt.query_into(KMTQAITYPE_NODEPERFDATA, &mut d) {
                        publish_voltage(r, physical, i, name, self.linked, d.Voltage);
                    }
                }
            }
        }
    }
}
fn publish_adapter(r: &mut Resource, p: u32, linked: bool, d: &D3DKMT_ADAPTER_PERFDATA) {
    for (key, label, unit, value) in [
        (
            "gpu-temp",
            "Температура GPU",
            Unit::Celsius,
            f64::from(d.Temperature) / 10.,
        ),
        ("gpu-fan", "Вентилятор", Unit::Rpm, f64::from(d.FanRPM)),
        (
            "gpu-mem-clock",
            "Частота видеопамяти",
            Unit::Mhz,
            d.MemoryFrequency as f64 / 1e6,
        ),
    ] {
        if value > 0. {
            if linked {
                r.diagnostics.sensor(
                    &format!("{key}-physical-{p}"),
                    &format!("{label} · адаптер {p}"),
                    unit,
                    value,
                    "WDDM",
                );
            } else {
                r.diagnostics.sensor(key, label, unit, value, "WDDM");
            }
        }
    }
}
fn publish_voltage(r: &mut Resource, p: u32, n: usize, name: &str, linked: bool, mv: u32) {
    if !(1..=4000).contains(&mv) {
        return;
    }
    let label = if linked {
        format!("Напряжение блока {n} ({name}) · адаптер {p}")
    } else {
        format!("Напряжение блока {n} ({name})")
    };
    r.diagnostics.sensor(
        &format!("gpu-wddm-{p}-{n}-v"),
        &label,
        Unit::Volts,
        f64::from(mv) / 1000.,
        "WDDM",
    );
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn linked_cards_and_engines_stay_separate_and_limits_are_not_observations() {
        let mut r = Resource::new("gpu", "", "LDA", Kind::Gpu);
        for (p, t, v) in [(0, 523, 900), (1, 615, 1050)] {
            publish_adapter(
                &mut r,
                p,
                true,
                &D3DKMT_ADAPTER_PERFDATA {
                    Temperature: t,
                    ..Default::default()
                },
            );
            publish_voltage(&mut r, p, 2, "3D", true, v);
        }
        let d = D3DKMT_NODE_PERFDATA {
            VoltageMax: 1400,
            VoltageMaxOC: 1550,
            ..Default::default()
        };
        publish_voltage(&mut r, 0, 1, "GPU", true, d.Voltage);
        assert_eq!(r.diagnostics.sensors.len(), 4);
        assert_eq!(
            r.diagnostics
                .get("gpu-temp-physical-1")
                .unwrap()
                .series
                .value,
            Some(61.5)
        );
        assert_eq!(
            r.diagnostics.get("gpu-wddm-0-2-v").unwrap().series.value,
            Some(0.9)
        );
        assert!(
            r.diagnostics.get("gpu-core-v").is_none() && r.diagnostics.get("gpu-hotspot").is_none()
        );
        assert_eq!(r.diagnostics.connector_inputs().count(), 0);
    }
}
