//! Level Zero Sysman standalone API (zes_api.h). The card domain is never inferred by summing tiles.
use super::{Handle, Library, Resource, Unit, system_library};
use std::{
    collections::BTreeMap,
    ptr::null_mut,
    time::{Duration, Instant},
};
type Status = u32;
type Enumerate = unsafe extern "C" fn(Handle, *mut u32, *mut Handle) -> Status;
#[repr(C)]
#[derive(Default)]
struct Pci {
    stype: u32,
    next: Handle,
    address: [u32; 4],
    generation: i32,
    width: i32,
    bandwidth: i64,
    counters: [u8; 3],
}
#[repr(C)]
#[derive(Default)]
struct Temp {
    stype: u32,
    next: Handle,
    kind: u32,
    tile: u8,
    tile_id: u32,
    max: f64,
    thresholds: [u8; 3],
}
#[repr(C)]
#[derive(Default)]
struct Frequency {
    stype: u32,
    next: Handle,
    kind: u32,
    tile: u8,
    tile_id: u32,
    can_control: u8,
    throttle_events: u8,
    min: f64,
    max: f64,
}
#[repr(C)]
#[derive(Default)]
struct FrequencyState {
    stype: u32,
    next: Handle,
    voltage: f64,
    request: f64,
    tdp: f64,
    efficient: f64,
    actual: f64,
    throttle: u32,
}
#[derive(Clone, Copy, Default)]
#[repr(C)]
struct Energy {
    uj: u64,
    us: u64,
}
#[derive(Clone, Copy)]
struct CardSample {
    domain: usize,
    energy: Energy,
    at: Instant,
}
type PciFn = unsafe extern "C" fn(Handle, *mut Pci) -> Status;
type Properties = unsafe extern "C" fn(Handle, *mut Temp) -> Status;
type State = unsafe extern "C" fn(Handle, *mut f64) -> Status;
type Card = unsafe extern "C" fn(Handle, *mut Handle) -> Status;
type Counter = unsafe extern "C" fn(Handle, *mut Energy) -> Status;
type Drivers = unsafe extern "C" fn(*mut u32, *mut Handle) -> Status;
pub(super) struct Intel {
    _lib: Library,
    drivers: Drivers,
    devices: Enumerate,
    pci: PciFn,
    temps: Option<Enumerate>,
    prop: Option<Properties>,
    state: Option<State>,
    frequencies: Option<Enumerate>,
    frequency_properties: Option<unsafe extern "C" fn(Handle, *mut Frequency) -> Status>,
    frequency_state: Option<unsafe extern "C" fn(Handle, *mut FrequencyState) -> Status>,
    card: Option<Card>,
    energy: Option<Counter>,
    last: BTreeMap<[u32; 3], CardSample>,
}
fn handles(mut call: impl FnMut(*mut u32, *mut Handle) -> Status) -> Vec<Handle> {
    let mut n = 0;
    if call(&mut n, null_mut()) != 0 || !(1..=256).contains(&n) {
        return vec![];
    }
    let mut v = vec![null_mut(); n as usize];
    if call(&mut n, v.as_mut_ptr()) != 0 || n as usize > v.len() {
        return vec![];
    }
    v.truncate(n as usize);
    v.retain(|p| !p.is_null());
    v
}
fn watts(previous: CardSample, current: CardSample) -> Option<f64> {
    if previous.domain != current.domain
        || current.at.checked_duration_since(previous.at)? > Duration::from_secs(10)
    {
        return None;
    }
    let dt = current.energy.us.checked_sub(previous.energy.us)?;
    let delta = current.energy.uj.checked_sub(previous.energy.uj)?;
    (1..=10_000_000)
        .contains(&dt)
        .then(|| delta as f64 / dt as f64)
}
fn domain_metric(r: &mut Resource, tile: u8, id: u32, k: &str, label: &str, unit: Unit, v: f64) {
    if tile == 0 {
        r.diagnostics.sensor(k, label, unit, v, "Intel Level Zero");
    } else {
        r.diagnostics.sensor(
            &format!("{k}-tile-{id}"),
            &format!("{label} · тайл {id}"),
            unit,
            v,
            "Intel Level Zero",
        );
    }
}
fn frequency_metrics(r: &mut Resource, f: &Frequency, v: &FrequencyState) {
    let (clock, clock_label, rail, rail_label) = match f.kind {
        0 => ("gpu-clock", "Частота ядра", "gpu-core-v", "Напряжение ядра"),
        1 => (
            "gpu-mem-clock",
            "Частота видеопамяти",
            "gpu-memory-v",
            "Напряжение видеопамяти",
        ),
        2 => (
            "gpu-video-clock",
            "Частота видеоблока",
            "gpu-media-v",
            "Напряжение видеоблока",
        ),
        _ => return,
    };
    domain_metric(
        r,
        f.tile,
        f.tile_id,
        clock,
        clock_label,
        Unit::Mhz,
        v.actual,
    );
    domain_metric(
        r,
        f.tile,
        f.tile_id,
        rail,
        rail_label,
        Unit::Volts,
        v.voltage,
    );
}
impl Intel {
    pub(super) fn open() -> Option<Self> {
        unsafe {
            let lib = system_library("ze_loader.dll")?;
            let init = *lib
                .get::<unsafe extern "C" fn(u32) -> Status>(b"zesInit")
                .ok()?;
            if init(0) != 0 {
                return None;
            }
            Some(Self {
                drivers: *lib.get(b"zesDriverGet").ok()?,
                devices: *lib.get(b"zesDeviceGet").ok()?,
                pci: *lib.get(b"zesDevicePciGetProperties").ok()?,
                temps: lib.get(b"zesDeviceEnumTemperatureSensors").ok().map(|s| *s),
                prop: lib.get(b"zesTemperatureGetProperties").ok().map(|s| *s),
                state: lib.get(b"zesTemperatureGetState").ok().map(|s| *s),
                frequencies: lib.get(b"zesDeviceEnumFrequencyDomains").ok().map(|s| *s),
                frequency_properties: lib.get(b"zesFrequencyGetProperties").ok().map(|s| *s),
                frequency_state: lib.get(b"zesFrequencyGetState").ok().map(|s| *s),
                card: lib.get(b"zesDeviceGetCardPowerDomain").ok().map(|s| *s),
                energy: lib.get(b"zesPowerGetEnergyCounter").ok().map(|s| *s),
                last: Default::default(),
                _lib: lib,
            })
        }
    }
    pub(super) fn sample(&mut self, r: &mut Resource, p: [u32; 3]) {
        unsafe {
            let old = self.last.remove(&p);
            let mut device = None;
            for driver in handles(|n, v| (self.drivers)(n, v)) {
                for d in handles(|n, v| (self.devices)(driver, n, v)) {
                    let mut info = Pci {
                        stype: 2,
                        ..Default::default()
                    };
                    if (self.pci)(d, &mut info) == 0
                        && info.address[1..] == p
                        && device.replace(d).is_some()
                    {
                        return;
                    }
                }
            }
            let Some(d) = device else { return };
            if let (Some(en), Some(properties), Some(state)) = (
                self.frequencies,
                self.frequency_properties,
                self.frequency_state,
            ) {
                for h in handles(|n, v| en(d, n, v)) {
                    let mut f = Frequency {
                        stype: 0x9,
                        ..Default::default()
                    };
                    let mut v = FrequencyState {
                        stype: 0x1b,
                        voltage: -1.,
                        actual: -1.,
                        ..Default::default()
                    };
                    if properties(h, &mut f) == 0 && state(h, &mut v) == 0 {
                        frequency_metrics(r, &f, &v);
                    }
                }
            }
            let source = "Intel Level Zero";
            if let (Some(card), Some(read)) = (self.card, self.energy) {
                let mut domain = null_mut();
                let mut now = Energy::default();
                if card(d, &mut domain) == 0 && !domain.is_null() && read(domain, &mut now) == 0 {
                    let current = CardSample {
                        domain: domain as usize,
                        energy: now,
                        at: Instant::now(),
                    };
                    if let Some(w) = old.and_then(|prev| watts(prev, current)) {
                        r.diagnostics
                            .sensor("gpu-power", "Мощность платы", Unit::Watts, w, source);
                    }
                    self.last.insert(p, current);
                }
            }
            if let (Some(en), Some(prop), Some(read)) = (self.temps, self.prop, self.state) {
                for h in handles(|n, v| en(d, n, v)) {
                    let mut s = Temp {
                        stype: 0x14,
                        ..Default::default()
                    };
                    let mut v = 0.;
                    if prop(h, &mut s) != 0 || read(h, &mut v) != 0 {
                        continue;
                    }
                    let (k, l) = match s.kind {
                        0 => ("gpu-sensors-max", "Максимум датчиков устройства"),
                        1 => ("gpu-hotspot", "Hotspot · максимум датчиков GPU"),
                        2 => ("gpu-vram-temp", "Температура VRAM"),
                        6 => ("gpu-board-temp", "Температура платы"),
                        8 => ("gpu-vrm-temp", "Температура VRM"),
                        _ => continue,
                    };
                    domain_metric(r, s.tile, s.tile_id, k, l, Unit::Celsius, v);
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tile_voltage_is_not_board_voltage_and_requested_clock_is_not_actual() {
        let mut r = Resource::new("g", "", "Arc", crate::performance::Kind::Gpu);
        frequency_metrics(
            &mut r,
            &Frequency {
                kind: 1,
                tile: 1,
                tile_id: 2,
                ..Default::default()
            },
            &FrequencyState {
                actual: -1.,
                request: 2100.,
                voltage: 1.1,
                ..Default::default()
            },
        );
        frequency_metrics(
            &mut r,
            &Frequency::default(),
            &FrequencyState {
                actual: 750.,
                voltage: -1.,
                ..Default::default()
            },
        );
        assert_eq!(r.diagnostics.sensors.len(), 2);
        assert_eq!(
            r.diagnostics.get("gpu-clock").unwrap().series.value,
            Some(750.)
        );
        assert_eq!(
            r.diagnostics
                .get("gpu-memory-v-tile-2")
                .unwrap()
                .series
                .value,
            Some(1.1)
        );
    }
    #[test]
    fn power_needs_two_monotonic_samples_of_the_same_domain() {
        let p = CardSample {
            domain: 7,
            energy: Energy { uj: 3, us: 50 },
            at: Instant::now(),
        };
        let next = CardSample {
            domain: 7,
            energy: Energy {
                uj: 35_000_003,
                us: 1_000_050,
            },
            at: p.at + Duration::from_secs(1),
        };
        assert_eq!(watts(p, next), Some(35.));
        assert_eq!(watts(p, p), None);
        for bad in [
            CardSample { domain: 8, ..next },
            CardSample {
                at: p.at + Duration::from_secs(20),
                ..next
            },
            CardSample {
                energy: Energy {
                    uj: 0,
                    ..next.energy
                },
                ..next
            },
            CardSample {
                energy: Energy {
                    us: 20_000_000,
                    ..next.energy
                },
                ..next
            },
        ] {
            assert_eq!(watts(p, bad), None);
        }
    }
}
