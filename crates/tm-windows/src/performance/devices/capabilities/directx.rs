use super::{Fact, IDXGIAdapter1, fact, system_library};
use std::ffi::c_void;
use windows::{
    Win32::{
        AI::MachineLearning::DirectML::IDMLDevice,
        Graphics::{Direct3D::*, Direct3D11::*, Direct3D12::*},
    },
    core::{GUID, HRESULT, Interface},
};

fn level(fl: D3D_FEATURE_LEVEL) -> String {
    format!("{}_{}", fl.0 >> 12, (fl.0 >> 8) & 15)
}
const LEVELS: [D3D_FEATURE_LEVEL; 5] = [
    D3D_FEATURE_LEVEL_12_2,
    D3D_FEATURE_LEVEL_12_1,
    D3D_FEATURE_LEVEL_12_0,
    D3D_FEATURE_LEVEL_11_1,
    D3D_FEATURE_LEVEL_11_0,
];
pub(super) fn probe(a: &IDXGIAdapter1, out: &mut Vec<Fact>) {
    unsafe {
        let mut dev = None;
        if D3D12CreateDevice::<_, ID3D12Device>(a, D3D_FEATURE_LEVEL_11_0, &mut dev).is_ok()
            && let Some(dev) = dev
        {
            let mut levels = D3D12_FEATURE_DATA_FEATURE_LEVELS {
                NumFeatureLevels: LEVELS.len() as u32,
                pFeatureLevelsRequested: LEVELS.as_ptr(),
                ..Default::default()
            };
            let version = if dev
                .CheckFeatureSupport(
                    D3D12_FEATURE_FEATURE_LEVELS,
                    (&raw mut levels).cast(),
                    size_of_val(&levels) as u32,
                )
                .is_ok()
                && LEVELS.contains(&levels.MaxSupportedFeatureLevel)
            {
                format!("12 · FL {}", level(levels.MaxSupportedFeatureLevel))
            } else {
                "12 · FL ≥ 11_0".into()
            };
            fact(out, "Технологии", "DirectX", version, "Direct3D 12");
            fact(
                out,
                "Технологии",
                "DirectCompute",
                "Поддерживается",
                "Direct3D · FL ≥ 11_0",
            );
            // NVIDIA documents GPU_UPLOAD on its desktop GPUs as requiring enabled ReBAR.
            // A negative Options16 result cannot distinguish disabled BAR from an older runtime.
            if a.GetDesc1()
                .is_ok_and(|d| (d.VendorId, d.DeviceId) == (0x10de, 0x2c02))
            {
                let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS16::default();
                if dev
                    .CheckFeatureSupport(
                        D3D12_FEATURE_D3D12_OPTIONS16,
                        (&raw mut options).cast(),
                        size_of_val(&options) as u32,
                    )
                    .is_ok()
                    && options.GPUUploadHeapSupported.as_bool()
                {
                    fact(
                        out,
                        "Интерфейсы",
                        "Resizable BAR",
                        "Включён",
                        "Direct3D 12 · GPU Upload Heap на настольной GeForce",
                    );
                }
            }
            let mut opt = D3D12_FEATURE_DATA_D3D12_OPTIONS5::default();
            if dev
                .CheckFeatureSupport(
                    D3D12_FEATURE_D3D12_OPTIONS5,
                    (&raw mut opt).cast(),
                    size_of_val(&opt) as u32,
                )
                .is_ok()
            {
                let value = match opt.RaytracingTier {
                    D3D12_RAYTRACING_TIER_NOT_SUPPORTED => "Не поддерживается",
                    D3D12_RAYTRACING_TIER_1_0 => "DXR 1.0",
                    D3D12_RAYTRACING_TIER_1_1 => "DXR 1.1",
                    D3D12_RAYTRACING_TIER(12) => "DXR 1.2",
                    _ => "Поддерживается",
                };
                fact(
                    out,
                    "Технологии",
                    "Ray Tracing (DXR)",
                    value,
                    "Direct3D 12 · Options5",
                );
            }
            if directml(&dev) {
                fact(
                    out,
                    "Технологии",
                    "DirectML",
                    "Поддерживается",
                    "DirectML · создано устройство",
                );
            }
        } else {
            let mut dev = None;
            let mut fl = D3D_FEATURE_LEVEL::default();
            let levels = [
                D3D_FEATURE_LEVEL_11_1,
                D3D_FEATURE_LEVEL_11_0,
                D3D_FEATURE_LEVEL_10_1,
                D3D_FEATURE_LEVEL_10_0,
                D3D_FEATURE_LEVEL_9_3,
                D3D_FEATURE_LEVEL_9_2,
                D3D_FEATURE_LEVEL_9_1,
            ];
            if D3D11CreateDevice(
                a,
                D3D_DRIVER_TYPE_UNKNOWN,
                Default::default(),
                D3D11_CREATE_DEVICE_FLAG(0),
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut dev),
                Some(&mut fl),
                None,
            )
            .is_err()
            {
                return;
            }
            fact(
                out,
                "Технологии",
                "DirectX",
                format!("11 · FL {}", level(fl)),
                "Direct3D 11",
            );
            let mut opts = D3D11_FEATURE_DATA_D3D10_X_HARDWARE_OPTIONS::default();
            let supported = if fl.0 >= D3D_FEATURE_LEVEL_11_0.0 {
                true
            } else if let Some(dev) = dev
                && dev
                    .CheckFeatureSupport(
                        D3D11_FEATURE_D3D10_X_HARDWARE_OPTIONS,
                        (&raw mut opts).cast(),
                        size_of_val(&opts) as u32,
                    )
                    .is_ok()
            {
                opts.ComputeShaders_Plus_RawAndStructuredBuffers_Via_Shader_4_x
                    .as_bool()
            } else {
                return;
            };
            fact(
                out,
                "Технологии",
                "DirectCompute",
                if supported {
                    "Поддерживается"
                } else {
                    "Не поддерживается"
                },
                "Direct3D 11",
            );
        }
    }
}
fn directml(dev: &ID3D12Device) -> bool {
    // DirectML is optional on older Windows versions. Avoid a load-time import.
    type Create =
        unsafe extern "system" fn(*mut c_void, u32, *const GUID, *mut *mut c_void) -> HRESULT;
    let Some(lib) = system_library("DirectML.dll") else {
        return false;
    };
    unsafe {
        let Ok(create) = lib.get::<Create>(b"DMLCreateDevice") else {
            return false;
        };
        let mut result = std::ptr::null_mut();
        if create(dev.as_raw(), 0, &IDMLDevice::IID, &mut result).is_err() || result.is_null() {
            return false;
        }
        drop(IDMLDevice::from_raw(result));
        true
    }
}
