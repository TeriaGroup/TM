//! Optional NVAPI PowerMonitor V4 ABI (`NV_GPU_POWER_MONITOR_GET_{INFO,STATUS}_V4`).
//! Status V4 uses version **1** with the V4 size. A driver rejecting this ABI has no reading here.
use super::Handle;
use crate::performance::{Unit, diagnostics::Diagnostics};
use std::mem::{offset_of, size_of, transmute, zeroed};

const N: usize = 32;

#[repr(C)]
struct Channel {
    _device_and_limits: [u32; 3],
    kind: u32,
    rail: u8,
    fixed_uv: u32,
    _corrections_and_details: [u32; 9],
}
#[repr(C)]
struct Info {
    version: u32,
    supported: u8,
    _sampling: [u32; 2],
    mask: u32,
    _relationships_and_total: [u32; 5],
    channels: [Channel; N],
    _relationships: [[u32; 34]; N],
}
#[repr(C, align(8))]
struct Reading {
    _power_and_current: [u32; 4],
    uv: u32,
    _energy_tuples_and_details: [u32; 49],
}
#[repr(C)]
struct Status {
    version: u32,
    mask: u32,
    _total_and_reserved: [u32; 17],
    channels: [Reading; N],
    _relationship_mask: u32,
    _relationships: [[u32; 19]; N],
}
const _: () = {
    assert!(size_of::<Info>() == 0x18a8 && offset_of!(Info, channels) == 40);
    assert!(size_of::<Channel>() == 60 && offset_of!(Channel, fixed_uv) == 20);
    assert!(size_of::<Status>() == 0x24d8 && offset_of!(Status, channels) == 80);
    assert!(size_of::<Reading>() == 216 && offset_of!(Reading, uv) == 16);
};

type GetInfo = unsafe extern "C" fn(Handle, *mut Info) -> i32;
type GetStatus = unsafe extern "C" fn(Handle, *mut Status) -> i32;
pub(super) struct Monitor {
    info: GetInfo,
    status: GetStatus,
}
impl Monitor {
    pub(super) unsafe fn resolve(get: unsafe extern "C" fn(u32) -> Handle) -> Option<Self> {
        let (info, status) = unsafe { (get(0xc12eb19e), get(0xf40238ef)) };
        if info.is_null() || status.is_null() {
            return None;
        }
        Some(unsafe {
            Self {
                info: transmute::<Handle, GetInfo>(info),
                status: transmute::<Handle, GetStatus>(status),
            }
        })
    }
    pub(super) fn sample(&self, h: Handle, diagnostics: &mut Diagnostics) {
        // These C structs contain only integer fields. Reserved bytes must be zero on input.
        let mut info: Info = unsafe { zeroed() };
        info.version = (4 << 16) | size_of::<Info>() as u32;
        if unsafe { (self.info)(h, &mut info) } != 0 || info.supported == 0 {
            return;
        }
        let mut inputs = 0u32;
        for (i, ch) in info.channels.iter().enumerate() {
            // SENSOR / SENSOR_CLIENT_ALIGNED only. A fixed voltage is metadata, even when
            // the driver also echoes it in the status. Never use slot (FF) or board total (F5).
            if info.mask & (1 << i) != 0
                && matches!(ch.kind, 6 | 8)
                && ch.fixed_uv == 0
                && matches!(ch.rail, 0xda..=0xdc | 0xe4..=0xe7 | 0xfa..=0xfd)
            {
                inputs |= 1 << i;
            }
        }
        if inputs == 0 {
            return;
        }
        let mut status: Status = unsafe { zeroed() };
        status.version = (1 << 16) | size_of::<Status>() as u32;
        status.mask = inputs;
        if unsafe { (self.status)(h, &mut status) } != 0 {
            return;
        }
        for (i, ch) in info.channels.iter().enumerate() {
            if inputs & status.mask & (1 << i) == 0 {
                continue;
            }
            if info
                .channels
                .iter()
                .enumerate()
                .any(|(j, other)| j != i && inputs & (1 << j) != 0 && other.rail == ch.rail)
            {
                continue;
            }
            let uv = status.channels[i].uv;
            if !(1..=20_000_000).contains(&uv) {
                continue;
            }
            // The rail identifies an external input, not a pin count: e.g. DA is the
            // auxiliary input on GB203 but is also used on some boards with an 8-pin plug.
            let label = if inputs.count_ones() == 1 {
                "Напряжение разъёма питания".to_owned()
            } else {
                format!("Напряжение разъёма · линия {:02X}", ch.rail)
            };
            diagnostics.sensor(
                &format!("rail-input-{:02x}-v", ch.rail),
                &label,
                Unit::Volts,
                f64::from(uv) / 1_000_000.,
                "NVIDIA NVAPI · PowerMonitor",
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    unsafe extern "C" fn info(_: Handle, p: *mut Info) -> i32 {
        let m = unsafe { &mut *p };
        if m.version != 0x418a8 {
            return -9;
        }
        m.supported = 1;
        // External sensor is not tied to channel 2. Slot/board/core also report real voltages.
        for (i, rail, kind, fixed) in [
            (0, 0xf5, 1, 0),
            (1, 0xff, 8, 0),
            (2, 0x01, 6, 0),
            (3, 0xfa, 6, 12_000_000),
            (4, 0xfb, 1, 0),
            (6, 0xda, 8, 0),
            (9, 0xdb, 6, 0),
            (11, 0xfc, 6, 0),
            (21, 0xdc, 8, 0),
            (22, 0xdc, 8, 0),
        ] {
            m.mask |= 1 << i;
            m.channels[i].rail = rail;
            m.channels[i].kind = kind;
            m.channels[i].fixed_uv = fixed;
        }
        m.channels[7].rail = 0xfd;
        m.channels[7].kind = 8; // populated but not in the info mask
        0
    }
    unsafe extern "C" fn status(_: Handle, p: *mut Status) -> i32 {
        let s = unsafe { &mut *p };
        if s.version != 0x124d8 || s.mask != (1 << 6 | 1 << 9 | 1 << 11 | 1 << 21 | 1 << 22) {
            return -9;
        }
        s.mask = !(1 << 11); // missing from returned status
        for c in &mut s.channels {
            c.uv = 12_000_000;
        }
        s.channels[6].uv = 11_913_618;
        s.channels[9].uv = 0;
        0
    }
    unsafe extern "C" fn failed(h: Handle, p: *mut Status) -> i32 {
        unsafe {
            status(h, p);
        }
        -9
    }
    #[test]
    fn only_a_measured_unambiguous_external_rail_survives_both_masks() {
        let mut d = Diagnostics::default();
        Monitor {
            info,
            status: failed,
        }
        .sample(std::ptr::null_mut(), &mut d);
        assert!(d.sensors.is_empty());
        Monitor { info, status }.sample(std::ptr::null_mut(), &mut d);
        assert_eq!(d.sensors.len(), 1);
        let reading = &d.get("rail-input-da-v").unwrap().series;
        assert_eq!(
            (reading.unit, reading.value),
            (Unit::Volts, Some(11.913618))
        );
    }
}
