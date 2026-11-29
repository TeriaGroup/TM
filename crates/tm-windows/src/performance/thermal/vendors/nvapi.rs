//! Resolve a DXGI LUID to a single physical GPU before querying its sensors.
use super::{Handle, Library, Resource, Unit, system_library};
use std::ptr::null_mut;
mod power;
mod profile;
mod sensors;
type Status = unsafe extern "C" fn() -> i32;
type Enum = unsafe extern "C" fn(*mut Handle, *mut u32) -> i32;
type Info = unsafe extern "C" fn(Handle, *mut Logical) -> i32;
type Thermal = unsafe extern "C" fn(Handle, u32, *mut Settings) -> i32;
#[repr(C)]
struct Logical {
    version: u32,
    luid: *mut u64,
    count: u32,
    physical: [Handle; 64],
    reserved: [u32; 8],
}
#[repr(C)]
struct Settings {
    version: u32,
    count: u32,
    sensors: [[i32; 5]; 3],
}
pub(super) struct Nvapi {
    _lib: Library,
    unload: Status,
    devices: Enum,
    info: Info,
    read: Option<Thermal>,
    power: Option<power::Monitor>,
    sensors: sensors::Sensors,
    query: unsafe extern "C" fn(u32) -> Handle,
}
impl Nvapi {
    pub(super) fn open() -> Option<Self> {
        unsafe {
            let lib = system_library(if cfg!(target_pointer_width = "64") {
                "nvapi64.dll"
            } else {
                "nvapi.dll"
            })?;
            let get = *lib
                .get::<unsafe extern "C" fn(u32) -> Handle>(b"nvapi_QueryInterface")
                .ok()?;
            macro_rules! export {
                ($id:expr,$t:ty) => {{
                    let ptr = get($id);
                    if ptr.is_null() {
                        return None;
                    }
                    std::mem::transmute::<Handle, $t>(ptr)
                }};
            }
            let init = export!(0x0150e828, Status);
            let unload = export!(0xd22bdd7e, Status);
            let devices = export!(0x48b3ea59, Enum);
            let info = export!(0x842b066e, Info);
            let thermal = get(0xe3640a56);
            let read =
                (!thermal.is_null()).then(|| std::mem::transmute::<Handle, Thermal>(thermal));
            let power = power::Monitor::resolve(get);
            let sensors = sensors::Sensors::resolve(get);
            if init() != 0 {
                return None;
            }
            Some(Self {
                _lib: lib,
                unload,
                devices,
                info,
                read,
                power,
                sensors,
                query: get,
            })
        }
    }
    fn physical(&self, wanted: u64) -> Option<Handle> {
        unsafe {
            let mut count = 0;
            let mut handles = [null_mut(); 64];
            if (self.devices)(handles.as_mut_ptr(), &mut count) != 0 || count > 64 {
                return None;
            }
            for &h in &handles[..count as usize] {
                let mut luid = 0;
                let mut data = Logical {
                    version: (1 << 16) | size_of::<Logical>() as u32,
                    luid: &mut luid,
                    count: 0,
                    physical: [null_mut(); 64],
                    reserved: [0; 8],
                };
                if h.is_null()
                    || (self.info)(h, &mut data) != 0
                    || luid != wanted
                    || data.count != 1
                    || data.physical[0].is_null()
                {
                    continue;
                }
                return Some(data.physical[0]);
            }
            None
        }
    }
    pub(super) fn sample(&self, r: &mut Resource) {
        if let Some(physical) = super::gpu_luid(&r.key).and_then(|id| self.physical(id)) {
            unsafe {
                self.sensors.sample(physical, &mut r.diagnostics);
                if let Some(power) = &self.power {
                    power.sample(physical, &mut r.diagnostics);
                }
                let Some(read) = self.read else { return };
                let mut t = Settings {
                    version: (2 << 16) | size_of::<Settings>() as u32,
                    count: 0,
                    sensors: [[0; 5]; 3],
                };
                if read(physical, 15, &mut t) != 0 || t.count > 3 {
                    return;
                }
                for &[_, _, _, v, target] in &t.sensors[..t.count as usize] {
                    let (k, l) = match target {
                        1 => ("gpu-temp", "Температура GPU"),
                        2 => ("gpu-vram-temp", "Температура VRAM"),
                        4 => ("gpu-regulator-temp", "Температура питания GPU"),
                        8 => ("gpu-board-temp", "Температура платы"),
                        _ => continue,
                    };
                    r.diagnostics
                        .sensor(k, l, Unit::Celsius, f64::from(v), "NVIDIA NVAPI");
                }
            }
        }
    }
}
impl Drop for Nvapi {
    fn drop(&mut self) {
        unsafe {
            (self.unload)();
        }
    }
}
