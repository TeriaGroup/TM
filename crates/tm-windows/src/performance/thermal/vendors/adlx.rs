//! AMD's current metrics interface. Bind only the driver from System32 and retain the
//! SDK's typed ABI; the optional ADL/Overdrive path is independent of ADLX initialization.
use super::{Library, Resource, Unit, system_library};
use ::adlx::{Gpu, GpuList, Interface, PerformanceMonitoringServices, ffi};
use std::{ffi::CStr, ptr::null_mut};
mod sam;

pub(super) struct Adlx {
    system: *mut ffi::IADLXSystem,
    terminate: unsafe extern "C" fn() -> ffi::ADLX_RESULT,
    _lib: Library,
}
impl Adlx {
    pub(super) fn open() -> Option<Self> {
        unsafe {
            let lib = system_library("amdadlx64.dll")?;
            let init = (*lib
                .get::<ffi::ADLXInitialize_Fn>(ffi::ADLX_INIT_FUNCTION_NAME)
                .ok()?)?;
            let terminate = (*lib
                .get::<ffi::ADLXTerminate_Fn>(ffi::ADLX_TERMINATE_FUNCTION_NAME)
                .ok()?)?;
            let version = (u64::from(ffi::ADLX_VER_MAJOR) << 48)
                | (u64::from(ffi::ADLX_VER_MINOR) << 32)
                | (u64::from(ffi::ADLX_VER_RELEASE) << 16)
                | u64::from(ffi::ADLX_VER_BUILD_NUM);
            let mut system = null_mut();
            if init(version, &mut system) != ffi::ADLX_RESULT_ADLX_OK || system.is_null() {
                return None;
            }
            Some(Self {
                system,
                terminate,
                _lib: lib,
            })
        }
    }
    fn gpu_list(&self) -> Option<GpuList> {
        unsafe {
            let v = (*(*self.system).pVtbl).GetGPUs?;
            let mut list = null_mut();
            if v(self.system, &mut list) != 0 || list.is_null() {
                return None;
            }
            Some(GpuList::from_raw(list))
        }
    }
    fn interfaces(&self) -> Option<(GpuList, PerformanceMonitoringServices)> {
        let list = self.gpu_list()?;
        unsafe {
            let mut services = null_mut();
            if ((*(*self.system).pVtbl).GetPerformanceMonitoringServices?)(
                self.system,
                &mut services,
            ) != 0
                || services.is_null()
            {
                return None;
            }
            Some((list, PerformanceMonitoringServices::from_raw(services)))
        }
    }
    pub(super) fn profile(&self, pnp: &str) -> Option<Vec<crate::performance::diagnostics::Fact>> {
        use crate::performance::diagnostics::fact;
        let gpu = Self::gpu(&self.gpu_list()?, pnp)?;
        let mut out = vec![];
        if let Some(state) = sam::state(self, &gpu) {
            fact(
                &mut out,
                "Интерфейсы",
                "Resizable BAR",
                state,
                "AMD ADLX · Smart Access Memory",
            );
        }
        unsafe {
            let mut mib = 0;
            if let Some(f) = gpu.vtable().TotalVRAM
                && f(gpu.as_raw(), &mut mib) == 0
                && !matches!(mib, 0 | u32::MAX)
            {
                fact(
                    &mut out,
                    "Память",
                    "Объём видеопамяти",
                    format!("{mib} МиБ"),
                    "AMD ADLX",
                );
            }
            let mut value = std::ptr::null();
            if let Some(f) = gpu.vtable().VRAMType
                && f(gpu.as_raw(), &mut value) == 0
                && !value.is_null()
            {
                fact(
                    &mut out,
                    "Память",
                    "Тип видеопамяти",
                    CStr::from_ptr(value).to_string_lossy(),
                    "AMD ADLX",
                );
            }
            let (mut part, mut ver, mut date) =
                (std::ptr::null(), std::ptr::null(), std::ptr::null());
            if let Some(f) = gpu.vtable().BIOSInfo
                && f(gpu.as_raw(), &mut part, &mut ver, &mut date) == 0
                && !ver.is_null()
            {
                fact(
                    &mut out,
                    "Адаптер",
                    "Версия VBIOS",
                    CStr::from_ptr(ver).to_string_lossy(),
                    "AMD ADLX",
                );
            }
        }
        Some(out)
    }
    fn gpu(list: &GpuList, wanted: &str) -> Option<Gpu> {
        let size = list.size();
        if !(1..=128).contains(&size) {
            return None;
        }
        let mut found = None;
        for i in 0..size {
            let Ok(gpu) = list.at(i) else { continue };
            let mut p = std::ptr::null();
            let Some(pnp) = gpu.vtable().PNPString else {
                continue;
            };
            if unsafe { pnp(gpu.as_raw(), &mut p) } != 0 || p.is_null() {
                continue;
            }
            // PNPString is the hardware instance path, not the marketing name or list index.
            if unsafe { CStr::from_ptr(p) }
                .to_bytes()
                .eq_ignore_ascii_case(wanted.as_bytes())
                && found.replace(gpu).is_some()
            {
                return None;
            }
        }
        found
    }
    pub(super) fn sample(&self, r: &mut Resource) {
        let Some(id) = r.diagnostics.pnp.as_deref() else {
            return;
        };
        let Some((list, service)) = self.interfaces() else {
            return;
        };
        let Some(gpu) = Self::gpu(&list, id) else {
            return;
        };
        let (Ok(s), Ok(m)) = (
            service.supported_gpu_metrics(&gpu),
            service.current_gpu_metrics(&gpu),
        ) else {
            return;
        };
        macro_rules! metric {
            ($supports:ident, $read:ident, $key:literal, $label:literal, $unit:ident, $factor:expr) => {
                if s.$supports().ok() == Some(true)
                    && let Ok(value) = m.$read()
                {
                    r.diagnostics.sensor(
                        $key,
                        $label,
                        Unit::$unit,
                        f64::from(value) * $factor,
                        "AMD ADLX",
                    );
                }
            };
        }
        metric!(
            is_supported_gpu_usage,
            usage,
            "gpu-activity",
            "Загрузка GPU по данным драйвера",
            Percent,
            1.
        );
        metric!(
            is_supported_gpu_hotspot_temperature,
            hotspot_temperature,
            "gpu-hotspot",
            "Hotspot",
            Celsius,
            1.
        );
        metric!(
            is_supported_gpu_temperature,
            temperature,
            "gpu-temp",
            "Температура GPU",
            Celsius,
            1.
        );
        metric!(
            is_supported_gpu_voltage,
            voltage,
            "gpu-core-v",
            "Напряжение ядра",
            Volts,
            0.001
        );
        metric!(
            is_supported_gpu_total_board_power,
            total_board_power,
            "gpu-power",
            "Мощность платы",
            Watts,
            1.
        );
        metric!(
            is_supported_gpu_power,
            power,
            "gpu-reported-watts",
            "Мощность GPU",
            Watts,
            1.
        );
        metric!(
            is_supported_gpu_fan_speed,
            fan_speed,
            "gpu-fan",
            "Вентилятор",
            Rpm,
            1.
        );
        metric!(
            is_supported_gpu_clock_speed,
            clock_speed,
            "gpu-clock",
            "Частота ядра",
            Mhz,
            1.
        );
        metric!(
            is_supported_gpu_vram_clock_speed,
            vram_clock_speed,
            "gpu-mem-clock",
            "Частота видеопамяти",
            Mhz,
            1.
        );
        metric!(
            is_supported_gpu_intake_temperature,
            intake_temperature,
            "gpu-intake-temp",
            "Температура воздуха на входе",
            Celsius,
            1.
        );
    }
}
impl Drop for Adlx {
    fn drop(&mut self) {
        unsafe {
            (self.terminate)();
        }
    }
}
