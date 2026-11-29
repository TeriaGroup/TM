//! Independent read-only bindings for Intel Graphics Control Library (igcl_api.h v1-r1).
//! ControlLib is supplied by the Intel display driver. Bind the adapter by its Windows LUID.
use super::{Handle, Library, Resource, Unit, gpu_luid, system_library};
use crate::performance::diagnostics::Diagnostics;
use std::{
    collections::BTreeMap,
    mem::{offset_of, size_of, zeroed},
    ptr::null_mut,
    time::{Duration, Instant},
};

#[repr(C)]
#[derive(Default)]
struct InitArgs {
    size: u32,
    version: u8,
    app: u32,
    flags: u32,
    supported: u32,
    uid: [u32; 4],
}
#[repr(C)]
struct Device {
    size: u32,
    version: u8,
    id: *mut u64,
    id_size: u32,
    kind: u32,
    _functions: u32,
    _driver: u64,
    _firmware: [u64; 3],
    vendor: u32,
    _hardware: [u32; 5],
    _name: [u8; 100],
    _props: u32,
    _freq: u32,
    _subsystem: [u16; 2],
    _bdf: [u8; 3],
    _cores: u32,
    _reserved: [u8; 108],
}
#[repr(C)]
#[derive(Default, Copy, Clone)]
struct Item {
    supported: u8,
    units: u32,
    ty: u32,
    value: u64,
}
impl Item {
    fn measurement(self, unit: Unit) -> Option<f64> {
        let factor = match (unit, self.units) {
            (Unit::Volts, 3) | (Unit::Celsius, 5) | (Unit::Mhz, 0) | (Unit::Rpm, 9) => 1.,
            (Unit::Volts, 13) => 0.001,
            _ => return None,
        };
        let v = self.number()? * factor;
        (unit != Unit::Volts || v > 0.).then_some(v)
    }
    fn seconds(self) -> Option<f64> {
        self.number().filter(|&v| self.units == 7 && v >= 0.)
    }
    fn number(self) -> Option<f64> {
        if self.supported != 1 {
            return None;
        }
        let raw = match self.ty {
            0 => (self.value as i8) as f64,
            1 => (self.value as u8) as f64,
            2 => (self.value as i16) as f64,
            3 => (self.value as u16) as f64,
            4 => (self.value as i32) as f64,
            5 => (self.value as u32) as f64,
            6 => (self.value as i64) as f64,
            7 => self.value as f64,
            8 => f64::from(f32::from_bits(self.value as u32)),
            9 => f64::from_bits(self.value),
            _ => return None,
        };
        raw.is_finite().then_some(raw)
    }
}
#[repr(C)]
struct Psu {
    supported: u8,
    kind: u32,
    _energy: Item,
    voltage: Item,
}
// Intel removed the five obsolete VRAM limit flags from GetV2. The two entry points
// must receive different buffer sizes and different offsets for the fields after VRAM.
#[repr(C)]
struct Telemetry<const FLAGS: usize> {
    size: u32,
    version: u8,
    timestamp: Item,
    _gpu_energy: Item,
    core_v: Item,
    core_clock: Item,
    die_max: Item,
    activity: [Item; 3],
    _gpu_limit: [u8; 5],
    _mem_energy: Item,
    mem_v: Item,
    mem_clock: Item,
    _effective_clock_and_bandwidth: [Item; 3],
    mem_t: Item,
    _mem_limit: [u8; FLAGS],
    _card_energy: Item,
    psus: [Psu; 5],
    fans: [Item; 5],
    vr_t: Item,
    mem_vr_t: Item,
    sa_vr_t: Item,
    _extra: [Item; 6],
}
const _: () = {
    assert!(size_of::<InitArgs>() == 36 && size_of::<Item>() == 24 && size_of::<Psu>() == 56);
    assert!(size_of::<Telemetry<5>>() == 1024 && offset_of!(Telemetry<5>, psus) == 408);
    assert!(size_of::<Telemetry<0>>() == 1016 && offset_of!(Telemetry<0>, psus) == 400);
    #[cfg(target_pointer_width = "64")]
    assert!(size_of::<Device>() == 320 && offset_of!(Device, vendor) == 64);
};
impl<const FLAGS: usize> Telemetry<FLAGS> {
    fn publish(&self, d: &mut Diagnostics) {
        for (item, k, label, u) in [
            (self.core_v, "gpu-core-v", "Напряжение ядра", Unit::Volts),
            (self.core_clock, "gpu-clock", "Частота ядра", Unit::Mhz),
            (
                self.mem_clock,
                "gpu-mem-clock",
                "Частота видеопамяти",
                Unit::Mhz,
            ),
            (
                self.die_max,
                "gpu-hotspot",
                "Hotspot · максимум датчиков GPU",
                Unit::Celsius,
            ),
            (
                self.mem_v,
                "gpu-memory-v",
                "Напряжение видеопамяти",
                Unit::Volts,
            ),
            (
                self.mem_t,
                "gpu-vram-temp",
                "Температура VRAM",
                Unit::Celsius,
            ),
        ] {
            if let Some(v) = item.measurement(u) {
                d.sensor(k, label, u, v, "Intel IGCL");
            }
        }
        for (index, item) in self.fans.iter().enumerate() {
            if let Some(rpm) = item.measurement(Unit::Rpm) {
                let fan = index + 1;
                d.sensor(
                    &format!("gpu-fan-{fan}"),
                    &format!("Вентилятор {fan}"),
                    Unit::Rpm,
                    rpm,
                    "Intel IGCL",
                );
            }
        }
        if self.version > 0 {
            for (item, key, label) in [
                (self.vr_t, "gpu-vrm-temp", "Температура VRM ядра"),
                (
                    self.mem_vr_t,
                    "gpu-memory-vrm-temp",
                    "Температура VRM памяти",
                ),
                (
                    self.sa_vr_t,
                    "gpu-sa-vrm-temp",
                    "Температура VRM системного агента",
                ),
            ] {
                if let Some(v) = item.measurement(Unit::Celsius) {
                    d.sensor(key, label, Unit::Celsius, v, "Intel IGCL");
                }
            }
        }
        for (i, p) in self
            .psus
            .iter()
            .enumerate()
            .filter(|(_, p)| p.supported == 1)
        {
            let Some(v) = p.voltage.measurement(Unit::Volts).filter(|&v| v <= 20.) else {
                continue;
            };
            let (key, label) = match p.kind {
                1 => (
                    format!("rail-slot-igcl-{i}-v"),
                    format!("Напряжение слота PCIe · вход {}", i + 1),
                ),
                2 | 3 => (
                    format!("rail-input-igcl-{i}-v"),
                    format!(
                        "Напряжение разъёма {} · {}-pin",
                        i + 1,
                        if p.kind == 2 { 6 } else { 8 }
                    ),
                ),
                _ => continue,
            };
            d.sensor(&key, &label, Unit::Volts, v, "Intel IGCL");
        }
    }
}
type Init = unsafe extern "C" fn(*mut InitArgs, *mut Handle) -> u32;
type Close = unsafe extern "C" fn(Handle) -> u32;
type Enum = unsafe extern "C" fn(Handle, *mut u32, *mut Handle) -> u32;
type Props = unsafe extern "C" fn(Handle, *mut Device) -> u32;
type Get<const FLAGS: usize> = unsafe extern "C" fn(Handle, *mut Telemetry<FLAGS>) -> u32;
// ctl_pci_properties_t (igcl_api.h); address and speed each have their own header.
#[repr(C)]
#[derive(Default)]
struct PciProperties {
    size: u32,
    version: u8,
    address: [u32; 6],
    speed_size: u32,
    speed_version: u8,
    generation: i32,
    width: i32,
    bandwidth: i64,
    supported: u8,
    enabled: u8,
}
pub(super) struct Igcl {
    _lib: Library,
    api: Handle,
    close: Close,
    devices: Enum,
    properties: Props,
    v2: Option<Get<0>>,
    v1: Option<Get<5>>,
    previous: BTreeMap<u64, Activity>,
}

struct Activity {
    device: usize,
    layout: (usize, u8),
    at: Instant,
    timestamp: f64,
    counters: [Option<f64>; 3],
}
const MAX_INTERVAL: Duration = Duration::from_secs(10);
impl Activity {
    fn publish_since(&self, previous: &Self, d: &mut Diagnostics) {
        let dt = self.timestamp - previous.timestamp;
        if self.device != previous.device
            || self.layout != previous.layout
            || self.at.duration_since(previous.at) > MAX_INTERVAL
            || !(dt > 0. && dt <= MAX_INTERVAL.as_secs_f64())
        {
            return;
        }
        let channels = [
            ("gpu-activity", "Загрузка GPU по данным драйвера"),
            ("gpu-render-activity", "Загрузка блоков 3D и вычислений"),
            ("gpu-media-activity", "Загрузка мультимедийных блоков"),
        ];
        for ((now, old), (key, label)) in self.counters.iter().zip(previous.counters).zip(channels)
        {
            if let (Some(now), Some(old)) = (now, old) {
                d.sensor(
                    key,
                    label,
                    Unit::Percent,
                    (now - old) / dt * 100.,
                    "Intel IGCL",
                );
            }
        }
    }
}
impl Igcl {
    pub(super) fn open() -> Option<Self> {
        unsafe {
            let lib = system_library(if cfg!(target_pointer_width = "64") {
                "ControlLib.dll"
            } else {
                "ControlLib32.dll"
            })?;
            let init = *lib.get::<Init>(b"ctlInit").ok()?;
            let close = *lib.get(b"ctlClose").ok()?;
            let devices = *lib.get(b"ctlEnumerateDevices").ok()?;
            let properties = *lib.get(b"ctlGetDeviceProperties").ok()?;
            let v2 = lib.get(b"ctlPowerTelemetryGetV2").ok().map(|s| *s);
            let v1 = lib.get(b"ctlPowerTelemetryGet").ok().map(|s| *s);
            if v2.is_none()
                && v1.is_none()
                && lib
                    .get::<unsafe extern "C" fn(Handle, *mut PciProperties) -> u32>(
                        b"ctlPciGetProperties",
                    )
                    .is_err()
            {
                return None;
            }
            let mut args = InitArgs {
                size: size_of::<InitArgs>() as u32,
                app: 0x10001,
                flags: 1,
                ..Default::default()
            };
            let mut api = null_mut();
            if init(&mut args, &mut api) != 0 || api.is_null() {
                return None;
            }
            Some(Self {
                _lib: lib,
                api,
                close,
                devices,
                properties,
                v1,
                v2,
                previous: BTreeMap::new(),
            })
        }
    }
    pub(super) fn sample(&mut self, r: &mut Resource) {
        let Some(luid) = gpu_luid(&r.key) else { return };
        self.previous
            .retain(|_, old| old.at.elapsed() <= MAX_INTERVAL);
        let previous = self.previous.remove(&luid);
        let Some(h) = device(self.api, self.devices, self.properties, luid) else {
            return;
        };
        if let Some(current) = sample_sources(h, self.v2, self.v1, &mut r.diagnostics) {
            if let Some(old) = previous {
                current.publish_since(&old, &mut r.diagnostics);
            }
            self.previous.insert(luid, current);
        }
    }
    pub(super) fn profile(&self, luid: u64, out: &mut Vec<crate::performance::diagnostics::Fact>) {
        let Some(h) = device(self.api, self.devices, self.properties, luid) else {
            return;
        };
        type Read = unsafe extern "C" fn(Handle, *mut PciProperties) -> u32;
        const _: () =
            assert!(size_of::<PciProperties>() == 64 && offset_of!(PciProperties, supported) == 56);
        let mut p = PciProperties {
            size: size_of::<PciProperties>() as u32,
            address: [24, 0, 0, 0, 0, 0],
            speed_size: 24,
            ..Default::default()
        };
        if let Ok(get) = unsafe { self._lib.get::<Read>(b"ctlPciGetProperties") }
            && unsafe { get(h, &mut p) } == 0
        {
            let state = match (p.supported, p.enabled) {
                (1, 1) => "Включён",
                (1, 0) => "Выключен",
                (0, 0) => "Не поддерживается",
                _ => return,
            };
            crate::performance::diagnostics::fact(
                out,
                "Интерфейсы",
                "Resizable BAR",
                state,
                "Intel IGCL",
            );
        }
    }
}
fn device(api: Handle, enumerate: Enum, properties: Props, luid: u64) -> Option<Handle> {
    let mut count = 0;
    if unsafe { enumerate(api, &mut count, null_mut()) } != 0 || !(1..=64).contains(&count) {
        return None;
    }
    let mut handles = vec![null_mut(); count as usize];
    if unsafe { enumerate(api, &mut count, handles.as_mut_ptr()) } != 0 {
        return None;
    }
    let mut found = None;
    for &h in handles.get(..count as usize)? {
        if h.is_null() {
            continue;
        }
        let mut id = 0u64;
        let mut p: Device = unsafe { zeroed() };
        p.size = size_of::<Device>() as u32;
        p.id = &mut id;
        p.id_size = 8;
        if unsafe { properties(h, &mut p) } == 0
            && p.id_size == 8
            && p.kind == 1
            && p.vendor == 0x8086
            && id == luid
            && found.replace(h).is_some()
        {
            return None;
        }
    }
    found
}
const UNSUPPORTED_VERSION: u32 = 0x40000009;
fn sample_sources(
    h: Handle,
    v2: Option<Get<0>>,
    v1: Option<Get<5>>,
    d: &mut Diagnostics,
) -> Option<Activity> {
    if let Some(read) = v2 {
        match sample(h, read, d) {
            Err(UNSUPPORTED_VERSION | 0x4000000a | 0x4000000f | 0x40000015) => (),
            result => return result.ok().flatten(),
        }
    }
    sample(h, v1?, d).ok().flatten()
}
fn sample<const F: usize>(
    h: Handle,
    read: Get<F>,
    d: &mut Diagnostics,
) -> Result<Option<Activity>, u32> {
    for version in [1, 0] {
        let mut t: Telemetry<F> = unsafe { zeroed() };
        t.size = size_of::<Telemetry<F>>() as u32;
        t.version = version;
        match unsafe { read(h, &mut t) } {
            0 => {
                t.publish(d);
                return Ok(t.timestamp.seconds().map(|timestamp| Activity {
                    device: h as usize,
                    layout: (F, version),
                    at: Instant::now(),
                    timestamp,
                    counters: t.activity.map(Item::seconds),
                }));
            }
            UNSUPPORTED_VERSION if version > 0 => continue,
            rc => return Err(rc),
        }
    }
    Err(UNSUPPORTED_VERSION)
}
impl Drop for Igcl {
    fn drop(&mut self) {
        unsafe { (self.close)(self.api) };
    }
}
#[cfg(test)]
mod tests;
