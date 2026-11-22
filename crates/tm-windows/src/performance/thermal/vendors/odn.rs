//! AMD ADL OverdriveN: live status, not configured performance levels/voltages.
use super::{Handle, Library, Unit};
use crate::performance::diagnostics::Diagnostics;

type Caps = unsafe extern "C" fn(Handle, i32, *mut i32, *mut i32, *mut i32) -> i32;
type Temp = unsafe extern "C" fn(Handle, i32, i32, *mut i32) -> i32;
#[repr(C)]
#[derive(Default)]
struct Status {
    _clocks_levels_bus: [i32; 16],
    vddc_mv: i32,
    _vddci: i32,
}
type Current = unsafe extern "C" fn(Handle, i32, *mut Status) -> i32;
pub(super) struct OverdriveN {
    caps: Caps,
    temp: Option<Temp>,
    current: Option<Current>,
}
const SENSORS: [(i32, &str, &str); 7] = [
    (1, "gpu-temp", "Температура GPU"),
    (2, "gpu-vram-temp", "Температура VRAM"),
    (3, "gpu-vrm-temp", "Температура VRM ядра"),
    (4, "gpu-memory-vrm-temp", "Температура VRM памяти"),
    (5, "gpu-liquid-temp", "Температура жидкости"),
    (6, "gpu-plx-temp", "Температура моста PCIe"),
    (7, "gpu-hotspot", "Hotspot GPU"),
];
impl OverdriveN {
    pub(super) unsafe fn load(lib: &Library) -> Option<Self> {
        unsafe {
            let temp = lib.get(b"ADL2_OverdriveN_Temperature_Get").ok().map(|x| *x);
            let current = lib
                .get(b"ADL2_OverdriveN_PerformanceStatus_Get")
                .ok()
                .map(|x| *x);
            if temp.is_none() && current.is_none() {
                return None;
            }
            Some(Self {
                caps: *lib.get(b"ADL2_Overdrive_Caps").ok()?,
                temp,
                current,
            })
        }
    }
    pub(super) fn sample(&self, h: Handle, index: i32, d: &mut Diagnostics) {
        let (mut supported, mut enabled, mut version) = (0, 0, 0);
        if unsafe { (self.caps)(h, index, &mut supported, &mut enabled, &mut version) } != 0
            || supported != 1
            || version < 7
        {
            return;
        }
        if let Some(read) = self.current
            && d.get("gpu-core-v").is_none()
        {
            let mut s = Status::default();
            if unsafe { read(h, index, &mut s) } == 0 && (1..=4000).contains(&s.vddc_mv) {
                d.sensor(
                    "gpu-core-v",
                    "Напряжение ядра",
                    Unit::Volts,
                    f64::from(s.vddc_mv) / 1000.,
                    "AMD OverdriveN",
                );
            }
        }
        let Some(read) = self.temp else { return };
        for (kind, key, label) in SENSORS {
            if d.get(key).is_some() {
                continue;
            }
            let mut raw = i32::MIN;
            if unsafe { read(h, index, kind, &mut raw) } != 0 || raw <= 0 {
                continue;
            }
            // ADL returns millidegrees for EDGE only. Some absent auxiliary sensors return 54000.
            let c = if kind == 1 {
                f64::from(raw) / 1000.
            } else {
                f64::from(raw)
            };
            d.sensor(key, label, Unit::Celsius, c, "AMD OverdriveN");
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn overdriven_checks_caps_preserves_sources_and_decodes_edge_separately() {
        unsafe extern "C" fn caps(_: Handle, i: i32, s: *mut i32, _: *mut i32, v: *mut i32) -> i32 {
            unsafe {
                *s = 1;
                *v = i
            };
            0
        }
        unsafe extern "C" fn read(_: Handle, _: i32, k: i32, v: *mut i32) -> i32 {
            unsafe {
                *v = match k {
                    1 => 45_250,
                    2 => 54_000,
                    3 => 52,
                    7 => 68,
                    _ => 0,
                }
            };
            if k == 3 { -1 } else { 0 }
        }
        unsafe extern "C" fn state(_: Handle, _: i32, s: *mut Status) -> i32 {
            unsafe { (*s).vddc_mv = 975 };
            0
        }
        let api = OverdriveN {
            caps,
            temp: Some(read),
            current: Some(state),
        };
        let mut d = Diagnostics::default();
        let h = std::ptr::null_mut();
        api.sample(h, 6, &mut d);
        assert!(d.sensors.is_empty());
        api.sample(h, 7, &mut d);
        assert_eq!(d.sensors.len(), 3);
        assert_eq!(d.get("gpu-core-v").unwrap().series.value, Some(0.975));
        assert_eq!(d.get("gpu-temp").unwrap().series.value, Some(45.25));
        assert_eq!(d.get("gpu-hotspot").unwrap().series.value, Some(68.));
        d.sensors.clear();
        d.sensor("gpu-temp", "", Unit::Celsius, 41., "AMD ADLX");
        api.sample(h, 7, &mut d);
        assert_eq!(d.get("gpu-temp").unwrap().source, "AMD ADLX");
    }
}
