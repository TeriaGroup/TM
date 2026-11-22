//! Optional current-voltage and temperature queries. Use the driver's primary channel
//! index for each type; an array position alone does not identify a junction sensor.
use super::Handle;
use crate::performance::{Unit, diagnostics::Diagnostics};
use std::mem::{size_of, transmute, zeroed};

#[repr(C)]
#[derive(Default)]
struct CoreRail {
    version: u32,
    _header: [u32; 8],
    rail: u32,
    current_uv: u32,
    _reserved: [u32; 8],
}
#[repr(C)]
struct Channel {
    class: u32,
    kind: u32,
    location: u32,
    gpu: u32,
    _scaling: i32,
    _offset: i32,
    lo: i32,
    hi: i32,
    _simulation: u8,
    _flags: u8,
    _offset_hw: i32,
    _data: [u8; 44],
}
#[repr(C)]
struct Info {
    version: u32,
    mask: u32,
    _reserved: [u8; 32],
    channels: [Channel; 32],
    primary: [u8; 5],
}
#[repr(C)]
struct Status {
    version: u32,
    mask: u32,
    _reserved: [u8; 32],
    temps: [i32; 32],
}
const _: () = {
    assert!(size_of::<CoreRail>() == 76 && std::mem::offset_of!(CoreRail, current_uv) == 0x28);
    assert!(size_of::<Channel>() == 84 && size_of::<Info>() == 2736 && size_of::<Status>() == 168);
};
type ReadV = unsafe extern "C" fn(Handle, *mut CoreRail) -> i32;
type ReadInfo = unsafe extern "C" fn(Handle, *mut Info) -> i32;
type ReadStatus = unsafe extern "C" fn(Handle, *mut Status) -> i32;
pub(super) struct Sensors {
    voltage: Option<ReadV>,
    thermal: Option<(ReadInfo, ReadStatus)>,
}
impl Sensors {
    pub(super) unsafe fn resolve(get: unsafe extern "C" fn(u32) -> Handle) -> Self {
        unsafe {
            let v = get(0x465f9bcf);
            let i = get(0x0bc8163d);
            let s = get(0x65fe3aad);
            Self {
                voltage: (!v.is_null()).then(|| transmute::<Handle, ReadV>(v)),
                thermal: (!i.is_null() && !s.is_null()).then(|| {
                    (
                        transmute::<Handle, ReadInfo>(i),
                        transmute::<Handle, ReadStatus>(s),
                    )
                }),
            }
        }
    }
    pub(super) fn sample(&self, h: Handle, d: &mut Diagnostics) {
        let mut rail = CoreRail {
            version: 0x10000 | size_of::<CoreRail>() as u32,
            ..Default::default()
        };
        if self
            .voltage
            .is_some_and(|read| unsafe { read(h, &mut rail) } == 0)
            && rail.rail == 0
            && (1..=4_000_000).contains(&rail.current_uv)
        {
            d.sensor(
                "gpu-core-v",
                "Напряжение ядра",
                Unit::Volts,
                f64::from(rail.current_uv) / 1e6,
                "NVIDIA NVAPI · Vcore",
            );
        }
        let Some((info, status)) = self.thermal else {
            return;
        };
        let mut meta: Info = unsafe { zeroed() };
        meta.version = 0x20000 | size_of::<Info>() as u32;
        meta.primary.fill(u8::MAX);
        if unsafe { info(h, &mut meta) } != 0 {
            return;
        }
        let mask = meta
            .primary
            .iter()
            .filter(|&&i| i < 32)
            .fold(0u32, |m, &i| m | (1 << i))
            & meta.mask;
        if mask == 0 {
            return;
        }
        let mut values = Status {
            version: 0x20000 | size_of::<Status>() as u32,
            mask,
            _reserved: [0; 32],
            temps: [i32::MIN; 32],
        };
        if unsafe { status(h, &mut values) } == 0 {
            meta.publish(d, &values);
        }
    }
}
impl Info {
    fn publish(&self, d: &mut Diagnostics, s: &Status) {
        for (kind, (key, label)) in [
            ("gpu-temp", "Температура GPU"),
            ("gpu-hotspot", "Hotspot GPU"),
            ("gpu-board-temp", "Температура платы"),
            ("gpu-vram-temp", "Температура VRAM"),
            ("gpu-regulator-temp", "Температура питания GPU"),
        ]
        .into_iter()
        .enumerate()
        {
            let index = usize::from(self.primary[kind]);
            let Some(ch) = self.channels.get(index) else {
                continue;
            };
            if self.mask & s.mask & (1 << index) == 0
                || ch.class == 0
                || ch.kind != kind as u32
                || ch.gpu != 0
                || (kind <= 1 && ch.location != 0)
            {
                continue;
            }
            // NVAPI Q24.8. GB203 can advertise GPU_MAX but return 255 °C with maxTemp=150.
            let raw = s.temps[index];
            if ch.lo < ch.hi
                && (ch.lo..=ch.hi).contains(&raw)
                && (-80 * 256..=200 * 256).contains(&raw)
            {
                d.sensor(
                    key,
                    label,
                    Unit::Celsius,
                    f64::from(raw) / 256.,
                    "NVIDIA NVAPI · термодатчики",
                );
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn picks_typed_primary_sensor_and_never_reports_blackwell_sentinel_or_wrong_target() {
        let mut info: Info = unsafe { zeroed() };
        info.primary = [255, 7, 255, 4, 255];
        info.mask = (1 << 4) | (1 << 7);
        for (i, kind) in [(7, 1), (4, 3)] {
            let ch = &mut info.channels[i];
            ch.class = 2;
            ch.kind = kind;
            ch.lo = -40 * 256;
            ch.hi = 150 * 256;
        }
        let mut s: Status = unsafe { zeroed() };
        s.mask = info.mask;
        s.temps[4] = 55 * 256;
        s.temps[7] = 255 * 256;
        let mut d = Diagnostics::default();
        info.publish(&mut d, &s);
        assert!(d.get("gpu-hotspot").is_none());
        assert_eq!(d.get("gpu-vram-temp").unwrap().series.value, Some(55.));
        s.temps[7] = 61 * 256 + 128;
        info.channels[7].kind = 0;
        info.publish(&mut d, &s);
        assert!(d.get("gpu-hotspot").is_none());
        info.channels[7].kind = 1;
        s.mask = 1 << 4;
        info.publish(&mut d, &s);
        assert!(d.get("gpu-hotspot").is_none());
        s.mask = info.mask;
        info.publish(&mut d, &s);
        assert_eq!(d.get("gpu-hotspot").unwrap().series.value, Some(61.5));
    }
}
