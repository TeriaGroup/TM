//! Optional read-only driver APIs. Match physical PCI devices, not enumeration order.
use crate::performance::{Resource, Unit};
use libloading::os::windows::Library;
use std::ffi::{c_int, c_void};
use windows_sys::Win32::System::LibraryLoader::LOAD_LIBRARY_SEARCH_SYSTEM32;
mod adl_profile;
mod adlx;
mod igcl;
mod intel;
mod nvapi;
mod odn;
type Handle = *mut c_void;
pub(in crate::performance) fn system_library(name: &str) -> Option<Library> {
    unsafe { Library::load_with_flags(name, LOAD_LIBRARY_SEARCH_SYSTEM32).ok() }
}
fn nvml_library() -> Option<Library> {
    if let Some(dll) = system_library("nvml.dll") {
        return Some(dll);
    }
    // Some older Windows packages install NVML alongside nvidia-smi in Program Files.
    let path = super::program_files()?.join(r"NVIDIA Corporation\NVSMI\nvml.dll");
    unsafe { Library::load_with_flags(path, LOAD_LIBRARY_SEARCH_SYSTEM32).ok() }
}
#[derive(Default)]
pub(in crate::performance) struct Drivers {
    nv: Option<Nvml>,
    nvapi: Option<nvapi::Nvapi>,
    amd: Option<Adl>,
    adlx: Option<adlx::Adlx>,
    intel: Option<intel::Intel>,
    igcl: Option<igcl::Igcl>,
}
impl Drivers {
    pub(in crate::performance) fn reconcile(
        &mut self,
        adapters: &[crate::performance::devices::Adapter],
    ) {
        let has = |v| adapters.iter().any(|a| a.vendor == Some(v));
        fn update<T>(slot: &mut Option<T>, present: bool, open: impl FnOnce() -> Option<T>) {
            if !present {
                *slot = None
            } else if slot.is_none() {
                *slot = open()
            }
        }
        update(&mut self.nv, has(0x10de), Nvml::open);
        update(&mut self.nvapi, has(0x10de), nvapi::Nvapi::open);
        update(&mut self.amd, has(0x1002), Adl::open);
        update(&mut self.adlx, has(0x1002), adlx::Adlx::open);
        update(&mut self.intel, has(0x8086), intel::Intel::open);
        update(&mut self.igcl, has(0x8086), igcl::Igcl::open);
    }
    pub(in crate::performance) fn profiles(
        &self,
        adapters: &mut [crate::performance::devices::Adapter],
    ) {
        // Keep inventory queries out of the sensor sampling loop. Bind to the same physical device.
        for adapter in adapters {
            let Some((kmt, vendor)) = adapter.physical() else {
                continue;
            };
            let mut more = Vec::new();
            let mut raster = Default::default();
            if let Some(luid) = adapter.luid() {
                match vendor {
                    0x10de => {
                        if let Some(api) = &self.nvapi {
                            raster = api.profile(luid, &mut more)
                        }
                    }
                    0x8086 => {
                        if let Some(api) = &self.igcl {
                            api.profile(luid, &mut more)
                        }
                    }
                    _ => (),
                }
            }
            if vendor == 0x1002
                && let (Some(api), Some(pci)) = (&self.amd, kmt.address())
            {
                api.profile(pci, &mut more);
            }
            let extra = match vendor {
                0x10de => kmt.address().and_then(|pci| self.nv.as_ref()?.profile(pci)),
                0x1002 => kmt.devnode().and_then(|node| {
                    self.adlx
                        .as_ref()?
                        .profile(&crate::performance::wide_text(&node.id()?))
                }),
                _ => None,
            };
            more.extend(extra.into_iter().flatten());
            std::sync::Arc::make_mut(&mut adapter.profile).extend(more);
            adapter.board_profile(raster);
        }
    }
    pub(in crate::performance) fn sample(&mut self, r: &mut Resource) {
        if r.diagnostics.linked_gpu {
            return;
        }
        if r.diagnostics.vendor == Some(0x8086)
            && let Some(igcl) = &mut self.igcl
        {
            igcl.sample(r);
        }
        if r.diagnostics.vendor == Some(0x1002)
            && let Some(amd) = &self.adlx
        {
            amd.sample(r);
        }
        if r.diagnostics.vendor == Some(0x10de)
            && let Some(n) = &self.nvapi
        {
            n.sample(r);
        }
        if let Some(pci) = r.diagnostics.pci {
            match r.diagnostics.vendor {
                Some(0x10de) => {
                    if let Some(n) = &self.nv {
                        n.sample(r, pci)
                    }
                }
                Some(0x1002) => {
                    if let Some(a) = &self.amd {
                        a.sample(r, pci)
                    }
                }
                Some(0x8086) => {
                    if let Some(i) = &mut self.intel {
                        i.sample(r, pci)
                    }
                }
                _ => (),
            }
        }
    }
}
fn gpu_luid(key: &str) -> Option<u64> {
    let (hi, lo) = key.strip_prefix("gpu-0x")?.split_once("_0x")?;
    Some(
        (u64::from(u32::from_str_radix(hi, 16).ok()?) << 32)
            | u64::from(u32::from_str_radix(lo, 16).ok()?),
    )
}
type Status = unsafe extern "C" fn() -> c_int;
type Count = unsafe extern "C" fn(*mut u32) -> c_int;
type ByIndex = unsafe extern "C" fn(u32, *mut Handle) -> c_int;
type PciFn = unsafe extern "C" fn(Handle, *mut Pci) -> c_int;
type Unsigned = unsafe extern "C" fn(Handle, *mut u32) -> c_int;
type Selected = unsafe extern "C" fn(Handle, u32, *mut u32) -> c_int;
type TemperatureV = unsafe extern "C" fn(Handle, *mut Temperature) -> c_int;
#[repr(C)]
struct Temperature {
    version: u32,
    sensor: u32,
    celsius: i32,
}
fn nvml_hotspot(h: Handle, read: TemperatureV) -> Option<f64> {
    // nvml.h: NVML_TEMPERATURE_GPU_MAX is a reading, not a slowdown threshold.
    let mut t = Temperature {
        version: (1 << 24) | size_of::<Temperature>() as u32,
        sensor: 1,
        celsius: i32::MIN,
    };
    (unsafe { read(h, &mut t) } == 0 && (-80..=200).contains(&t.celsius))
        .then_some(f64::from(t.celsius))
}
type Fields = unsafe extern "C" fn(Handle, c_int, *mut Field) -> c_int;
#[repr(C)]
#[derive(Default)]
struct Pci {
    legacy: [u8; 16],
    domain: u32,
    bus: u32,
    device: u32,
    id: u32,
    sub_id: u32,
    address: [u8; 32],
}
#[repr(C)]
#[derive(Default)]
struct Field {
    id: u32,
    scope: u32,
    timestamp: i64,
    latency: i64,
    ty: u32,
    status: c_int,
    bits: u64,
}
struct Nvml {
    _lib: Library,
    initialized: bool,
    shutdown: Status,
    count: Count,
    by_index: ByIndex,
    pci: PciFn,
    power: Option<Unsigned>,
    temp: Option<Selected>,
    temperature_v: Option<TemperatureV>,
    clock: Option<Selected>,
    fields: Option<Fields>,
}
impl Nvml {
    fn profile(&self, pci: [u32; 3]) -> Option<Vec<crate::performance::diagnostics::Fact>> {
        use crate::performance::diagnostics::fact;
        let h = self.device(pci)?;
        let mut out = vec![];
        unsafe {
            for (key, label, unit) in [
                (
                    b"nvmlDeviceGetMemoryBusWidth".as_slice(),
                    "Ширина шины памяти",
                    " бит",
                ),
                (b"nvmlDeviceGetNumGpuCores".as_slice(), "Ядра GPU", ""),
            ] {
                let mut n = 0;
                if let Ok(f) = self._lib.get::<Unsigned>(key)
                    && f(h, &mut n) == 0
                    && n > 0
                    && n != u32::MAX
                {
                    fact(
                        &mut out,
                        if unit.is_empty() {
                            "Адаптер"
                        } else {
                            "Память"
                        },
                        label,
                        format!("{n}{unit}"),
                        "NVIDIA NVML",
                    );
                }
            }
            type Vbios = unsafe extern "C" fn(Handle, *mut u8, u32) -> c_int;
            type Capability = unsafe extern "C" fn(Handle, *mut i32, *mut i32) -> c_int;
            let (mut major, mut minor) = (0, 0);
            if let Ok(f) = self
                ._lib
                .get::<Capability>(b"nvmlDeviceGetCudaComputeCapability")
                && f(h, &mut major, &mut minor) == 0
                && major > 0
                && minor >= 0
            {
                fact(
                    &mut out,
                    "Технологии",
                    "CUDA",
                    format!("Compute Capability {major}.{minor}"),
                    "NVIDIA NVML",
                );
            }
            type Bar = unsafe extern "C" fn(Handle, *mut [u64; 3]) -> c_int;
            let mut bar = [0; 3];
            if let Ok(f) = self._lib.get::<Bar>(b"nvmlDeviceGetBAR1MemoryInfo")
                && f(h, &mut bar) == 0
                && !matches!(bar[0], 0 | u64::MAX)
            {
                fact(
                    &mut out,
                    "Интерфейсы",
                    "Размер окна BAR1",
                    Unit::Bytes.format(Some(bar[0] as f64)),
                    "NVIDIA NVML",
                );
            }
            let mut buf = [0; 96];
            if let Ok(f) = self._lib.get::<Vbios>(b"nvmlDeviceGetVbiosVersion")
                && f(h, buf.as_mut_ptr(), buf.len() as u32) == 0
            {
                fact(
                    &mut out,
                    "Адаптер",
                    "Версия VBIOS",
                    super::text(&buf),
                    "NVIDIA NVML",
                );
            }
        }
        Some(out)
    }
    fn open() -> Option<Self> {
        unsafe {
            let lib = nvml_library()?;
            let init = *lib
                .get::<Status>(b"nvmlInit_v2")
                .or_else(|_| lib.get(b"nvmlInit"))
                .ok()?;
            let mut api = Self {
                initialized: false,
                shutdown: *lib.get(b"nvmlShutdown").ok()?,
                count: *lib
                    .get(b"nvmlDeviceGetCount_v2")
                    .or_else(|_| lib.get(b"nvmlDeviceGetCount"))
                    .ok()?,
                by_index: *lib
                    .get(b"nvmlDeviceGetHandleByIndex_v2")
                    .or_else(|_| lib.get(b"nvmlDeviceGetHandleByIndex"))
                    .ok()?,
                pci: *lib
                    .get(b"nvmlDeviceGetPciInfo_v3")
                    .or_else(|_| lib.get(b"nvmlDeviceGetPciInfo_v2"))
                    .ok()?,
                power: lib.get(b"nvmlDeviceGetPowerUsage").ok().map(|s| *s),
                temp: lib.get(b"nvmlDeviceGetTemperature").ok().map(|s| *s),
                temperature_v: lib.get(b"nvmlDeviceGetTemperatureV").ok().map(|s| *s),
                clock: lib.get(b"nvmlDeviceGetClockInfo").ok().map(|s| *s),
                fields: lib.get(b"nvmlDeviceGetFieldValues").ok().map(|s| *s),
                _lib: lib,
            };
            // Do not decrement another NVML client's refcount if our initialization fails.
            if init() != 0 {
                return None;
            }
            api.initialized = true;
            Some(api)
        }
    }
    fn device(&self, p: [u32; 3]) -> Option<Handle> {
        unsafe {
            let mut count = 0;
            if (self.count)(&mut count) != 0 || count > 128 {
                return None;
            }
            let mut found = None;
            for i in 0..count {
                let mut h = std::ptr::null_mut();
                let mut info = Pci::default();
                if (self.by_index)(i, &mut h) != 0 || h.is_null() || (self.pci)(h, &mut info) != 0 {
                    continue;
                }
                let address = if info.address[0] == 0 {
                    super::text(&info.legacy)
                } else {
                    super::text(&info.address)
                };
                let func = address
                    .rsplit_once('.')
                    .and_then(|(_, n)| u32::from_str_radix(n, 16).ok());
                if p[0] == info.bus && p[1] == info.device && func == Some(p[2]) {
                    if found.is_some() {
                        return None;
                    }
                    found = Some(h);
                }
            }
            found
        }
    }
    fn sample(&self, r: &mut Resource, p: [u32; 3]) {
        let Some(h) = self.device(p) else { return };
        let mut sensor = |k, l, u, v| r.diagnostics.sensor(k, l, u, v, "NVIDIA NVML");
        unsafe {
            let mut v = 0;
            if self.power.is_some_and(|f| f(h, &mut v) == 0) {
                sensor(
                    "gpu-power",
                    "Мощность видеокарты",
                    Unit::Watts,
                    v as f64 / 1000.,
                )
            }
            if self.temp.is_some_and(|f| f(h, 0, &mut v) == 0) {
                sensor("gpu-temp", "Температура GPU", Unit::Celsius, v as f64)
            }
            if let Some(c) = self.temperature_v.and_then(|f| nvml_hotspot(h, f)) {
                sensor("gpu-hotspot", "Hotspot GPU", Unit::Celsius, c)
            }
            for (id, k, label) in [
                (0, "gpu-clock", "Частота ядра"),
                (2, "gpu-mem-clock", "Частота видеопамяти"),
            ] {
                if self.clock.is_some_and(|f| f(h, id, &mut v) == 0) {
                    sensor(k, label, Unit::Mhz, v as f64)
                }
            }
            let mut t = Field {
                id: 82,
                status: -1,
                ..Default::default()
            };
            if self.fields.is_some_and(|f| f(h, 1, &mut t) == 0) && t.status == 0 {
                let v = match t.ty {
                    0 => f64::from_bits(t.bits),
                    1 | 2 => (t.bits as u32) as f64,
                    3 => t.bits as f64,
                    4 => (t.bits as i64) as f64,
                    _ => return,
                };
                sensor("gpu-vram-temp", "Температура VRAM", Unit::Celsius, v);
            }
        }
    }
}
impl Drop for Nvml {
    fn drop(&mut self) {
        if self.initialized {
            unsafe {
                (self.shutdown)();
            }
        }
    }
}

type Alloc = unsafe extern "system" fn(c_int) -> Handle;
type Create = unsafe extern "C" fn(Alloc, c_int, *mut Handle) -> c_int;
type Destroy = unsafe extern "C" fn(Handle) -> c_int;
type AdlCount = unsafe extern "C" fn(Handle, *mut c_int) -> c_int;
type AdlInfo = unsafe extern "C" fn(Handle, *mut Adapter, c_int) -> c_int;
type LogFn = unsafe extern "C" fn(Handle, c_int, *mut Log) -> c_int;
type LegacyTemp = unsafe extern "C" fn(Handle, c_int, c_int, *mut [c_int; 2]) -> c_int;
#[repr(C)]
#[derive(Default)]
struct Activity {
    size: c_int,
    engine_clock: c_int,
    memory_clock: c_int,
    vddc: c_int,
    rest: [c_int; 6],
}
impl Activity {
    fn publish(&self, r: &mut Resource) {
        // ADLPMActivity: clocks are in 10 kHz and VDDC in mV. No zero-as-sensor fallback.
        for (v, k, label, unit, factor) in [
            (
                self.engine_clock,
                "gpu-clock",
                "Частота ядра",
                Unit::Mhz,
                0.01,
            ),
            (
                self.memory_clock,
                "gpu-mem-clock",
                "Частота видеопамяти",
                Unit::Mhz,
                0.01,
            ),
            (
                self.vddc,
                "gpu-core-v",
                "Напряжение ядра",
                Unit::Volts,
                0.001,
            ),
        ] {
            if v > 0 {
                r.diagnostics
                    .sensor(k, label, unit, f64::from(v) * factor, "AMD Overdrive 5");
            }
        }
    }
}
unsafe extern "C" {
    fn malloc(n: usize) -> Handle;
}
unsafe extern "system" fn allocate(n: c_int) -> Handle {
    if n > 0 {
        unsafe { malloc(n as usize) }
    } else {
        std::ptr::null_mut()
    }
}
#[derive(Clone, Copy)]
#[repr(C)]
struct Adapter {
    size: c_int,
    index: c_int,
    udid: [u8; 256],
    bus: c_int,
    device: c_int,
    function: c_int,
    vendor: c_int,
    name: [u8; 256],
    display: [u8; 256],
    present: c_int,
    exist: c_int,
    driver: [u8; 256],
    driver_ext: [u8; 256],
    pnp: [u8; 256],
    display_index: c_int,
}
#[repr(C)]
struct Log {
    size: c_int,
    sensors: [[c_int; 2]; 256],
}
type AdlId = unsafe extern "C" fn(Handle, c_int, *mut c_int) -> c_int;
struct Adl {
    _lib: Library,
    h: Handle,
    destroy: Destroy,
    count: AdlCount,
    info: AdlInfo,
    log: Option<LogFn>,
    legacy: Option<LegacyTemp>,
    activity: Option<unsafe extern "C" fn(Handle, c_int, *mut Activity) -> c_int>,
    odn: Option<odn::OverdriveN>,
    physical: AdlId,
}
impl Adl {
    fn open() -> Option<Self> {
        unsafe {
            let lib = system_library(if cfg!(target_pointer_width = "64") {
                "atiadlxx.dll"
            } else {
                "atiadlxy.dll"
            })?;
            let create = *lib.get::<Create>(b"ADL2_Main_Control_Create").ok()?;
            let physical = *lib.get(b"ADL2_Adapter_ID_Get").ok()?;
            let (destroy, count, info) = (
                *lib.get(b"ADL2_Main_Control_Destroy").ok()?,
                *lib.get(b"ADL2_Adapter_NumberOfAdapters_Get").ok()?,
                *lib.get(b"ADL2_Adapter_AdapterInfo_Get").ok()?,
            );
            let log = lib.get(b"ADL2_New_QueryPMLogData_Get").ok().map(|s| *s);
            let legacy = lib.get(b"ADL2_Overdrive5_Temperature_Get").ok().map(|s| *s);
            let activity = lib
                .get(b"ADL2_Overdrive5_CurrentActivity_Get")
                .ok()
                .map(|s| *s);
            let odn = odn::OverdriveN::load(&lib);
            if log.is_none() && legacy.is_none() && activity.is_none() && odn.is_none() {
                return None;
            }
            let mut h = std::ptr::null_mut();
            if create(allocate, 1, &mut h) != 0 || h.is_null() {
                return None;
            }
            Some(Self {
                _lib: lib,
                h,
                destroy,
                count,
                info,
                log,
                legacy,
                activity,
                odn,
                physical,
            })
        }
    }
    fn index(&self, p: [u32; 3]) -> Option<c_int> {
        unsafe {
            let mut n = 0;
            if (self.count)(self.h, &mut n) != 0 || !(1..=256).contains(&n) {
                return None;
            }
            let mut blank: Adapter = std::mem::zeroed();
            blank.size = size_of::<Adapter>() as i32;
            let mut a = vec![blank; n as usize];
            if (self.info)(
                self.h,
                a.as_mut_ptr(),
                (a.len() * size_of::<Adapter>()) as c_int,
            ) != 0
            {
                return None;
            }
            let mut found = a.iter().filter(|a| {
                a.present != 0 && [a.bus as u32, a.device as u32, a.function as u32] == p
            });
            let a = found.next()?;
            let physical = |i| {
                let mut id = 0;
                ((self.physical)(self.h, i, &mut id) == 0 && id != 0).then_some(id)
            };
            let unique = physical(a.index);
            if found
                .any(|b| a.index != b.index && (unique.is_none() || physical(b.index) != unique))
            {
                return None;
            }
            Some(a.index)
        }
    }
    fn sample(&self, r: &mut Resource, p: [u32; 3]) {
        let Some(index) = self.index(p) else { return };
        unsafe {
            let mut log = Log {
                size: size_of::<Log>() as i32,
                sensors: [[0; 2]; 256],
            };
            if self.log.is_some_and(|f| f(self.h, index, &mut log) == 0) {
                for (i, k, l, u, factor) in [
                    (8, "gpu-temp", "Температура GPU", Unit::Celsius, 1.),
                    (9, "gpu-vram-temp", "Температура VRAM", Unit::Celsius, 1.),
                    (
                        12,
                        "gpu-liquid-temp",
                        "Температура жидкости",
                        Unit::Celsius,
                        1.,
                    ),
                    (
                        13,
                        "gpu-plx-temp",
                        "Температура моста PCIe",
                        Unit::Celsius,
                        1.,
                    ),
                    (
                        24,
                        "gpu-soc-vrm-temp",
                        "Температура VRM SoC",
                        Unit::Celsius,
                        1.,
                    ),
                    (
                        25,
                        "gpu-memory-vrm0-temp",
                        "Температура VRM памяти 0",
                        Unit::Celsius,
                        1.,
                    ),
                    (
                        26,
                        "gpu-memory-vrm1-temp",
                        "Температура VRM памяти 1",
                        Unit::Celsius,
                        1.,
                    ),
                    (
                        74,
                        "gpu-intake-temp",
                        "Температура воздуха на входе",
                        Unit::Celsius,
                        1.,
                    ),
                    (27, "gpu-hotspot", "Hotspot", Unit::Celsius, 1.),
                    (50, "gpu-gcd", "Hotspot GCD", Unit::Celsius, 1.),
                    (51, "gpu-mcd", "Hotspot MCD", Unit::Celsius, 1.),
                    (73, "gpu-power", "Мощность платы", Unit::Watts, 1.),
                    (
                        23,
                        "gpu-chip-power",
                        "Мощность чипа (ASIC)",
                        Unit::Watts,
                        1.,
                    ),
                    (
                        30,
                        "gpu-gfx-power",
                        "Мощность графического блока (GFX)",
                        Unit::Watts,
                        1.,
                    ),
                    (17, "gpu-soc-power", "Мощность SoC", Unit::Watts, 1.),
                    (
                        28,
                        "gpu-gfx-temp",
                        "Температура графического блока",
                        Unit::Celsius,
                        1.,
                    ),
                    (29, "gpu-soc-temp", "Температура SoC", Unit::Celsius, 1.),
                    (
                        10,
                        "gpu-vrm-temp",
                        "Температура VRM ядра",
                        Unit::Celsius,
                        1.,
                    ),
                    (
                        11,
                        "gpu-memory-vrm-temp",
                        "Температура VRM памяти",
                        Unit::Celsius,
                        1.,
                    ),
                    (
                        22,
                        "gpu-memory-v",
                        "Напряжение видеопамяти",
                        Unit::Volts,
                        0.001,
                    ),
                    (16, "gpu-soc-v", "Напряжение SoC", Unit::Volts, 0.001),
                    (21, "gpu-core-v", "Напряжение ядра", Unit::Volts, 0.001),
                    (14, "gpu-fan", "Вентилятор", Unit::Rpm, 1.),
                    (
                        19,
                        "gpu-activity",
                        "Загрузка GPU по данным драйвера",
                        Unit::Percent,
                        1.,
                    ),
                    (
                        20,
                        "gpu-memory-activity",
                        "Активность контроллера видеопамяти",
                        Unit::Percent,
                        1.,
                    ),
                    (1, "gpu-clock", "Частота ядра", Unit::Mhz, 1.),
                    (2, "gpu-mem-clock", "Частота видеопамяти", Unit::Mhz, 1.),
                ] {
                    let [supported, v] = log.sensors[i];
                    if supported != 0 && (u != Unit::Volts || v > 0) {
                        r.diagnostics.sensor(k, l, u, v as f64 * factor, "AMD ADL")
                    }
                }
            }
            if let Some(odn) = &self.odn {
                odn.sample(self.h, index, &mut r.diagnostics);
            }
            if r.diagnostics.get("gpu-temp").is_none() {
                let mut t = [size_of::<[c_int; 2]>() as c_int, 0];
                if self
                    .legacy
                    .is_some_and(|f| f(self.h, index, 0, &mut t) == 0)
                {
                    r.diagnostics.sensor(
                        "gpu-temp",
                        "Температура GPU",
                        Unit::Celsius,
                        f64::from(t[1]) / 1000.,
                        "AMD Overdrive 5",
                    );
                }
            }
            if ["gpu-core-v", "gpu-clock", "gpu-mem-clock"]
                .iter()
                .any(|k| r.diagnostics.get(k).is_none())
            {
                let mut act = Activity {
                    size: size_of::<Activity>() as c_int,
                    ..Default::default()
                };
                if self
                    .activity
                    .is_some_and(|f| f(self.h, index, &mut act) == 0)
                {
                    act.publish(r);
                }
            }
        }
    }
}
impl Drop for Adl {
    fn drop(&mut self) {
        unsafe {
            (self.destroy)(self.h);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gpu_max_is_an_optional_observation_not_core_temperature_or_a_limit() {
        unsafe extern "C" fn query(h: Handle, p: *mut Temperature) -> i32 {
            let (status, c) = unsafe { *h.cast::<(i32, i32)>() };
            let t = unsafe { &mut *p };
            if t.version != 0x0100000c || t.sensor != 1 {
                return 2;
            }
            t.celsius = c;
            status
        }
        for (mut sample, result) in [
            ((0, 65), Some(65.)),
            ((3, 44), None),
            ((0, 255), None),
            ((0, i32::MIN), None),
        ] {
            assert_eq!(nvml_hotspot((&raw mut sample).cast(), query), result);
        }
    }
    #[test]
    fn legacy_activity_fills_only_present_missing_channels_in_physical_units() {
        let mut r = Resource::new("g", "", "Radeon", crate::performance::Kind::Gpu);
        r.diagnostics
            .sensor("gpu-clock", "", Unit::Mhz, 812., "AMD ADLX");
        Activity {
            vddc: 975,
            engine_clock: 80000,
            memory_clock: 120000,
            ..Default::default()
        }
        .publish(&mut r);
        Activity::default().publish(&mut r);
        assert_eq!(
            r.diagnostics.get("gpu-core-v").unwrap().series.value,
            Some(0.975)
        );
        assert_eq!(
            r.diagnostics.get("gpu-mem-clock").unwrap().series.value,
            Some(1200.)
        );
        assert_eq!(
            r.diagnostics.get("gpu-clock").unwrap().series.value,
            Some(812.)
        );
        assert!(r.diagnostics.get("gpu-hotspot").is_none());
    }
}
