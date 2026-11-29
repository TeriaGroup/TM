//! ADLX IGPUTuning1.h / ISmartAccessMemory.h. The crate binds the older base ABI;
//! query the extended interface by IID before accessing its added method.
use super::{Adlx, Gpu, Interface, ffi};
use ::adlx::InterfaceImpl;
use std::ptr::null_mut;

type Base = ffi::IADLXInterface;
#[repr(C)]
struct Tuning1 {
    base: ffi::IADLXInterfaceVtbl,
    base_tuning_methods: [usize; 15],
    get_sam: unsafe extern "system" fn(
        *mut Base,
        *mut ffi::IADLXGPU,
        *mut *mut Base,
    ) -> ffi::ADLX_RESULT,
}
type Flag = unsafe extern "system" fn(*mut Base, *mut ffi::adlx_bool) -> ffi::ADLX_RESULT;
#[repr(C)]
struct Sam {
    base: ffi::IADLXInterfaceVtbl,
    supported: Flag,
    enabled: Flag,
}
pub(super) fn state(api: &Adlx, gpu: &Gpu) -> Option<&'static str> {
    unsafe {
        let mut service = null_mut();
        if ((*(*api.system).pVtbl).GetGPUTuningServices?)(api.system, &mut service) != 0
            || service.is_null()
        {
            return None;
        }
        let service = InterfaceImpl::from_raw(service.cast());
        let mut newer = null_mut();
        if (service.vtable().QueryInterface?)(
            service.as_raw(),
            windows::core::w!("IADLXGPUTuningServices1").0,
            &mut newer,
        ) != 0
            || newer.is_null()
        {
            return None;
        }
        let newer = InterfaceImpl::from_raw(newer.cast());
        let tuning = &*(*newer.as_raw()).pVtbl.cast::<Tuning1>();
        let mut sam = null_mut();
        if (tuning.get_sam)(newer.as_raw(), gpu.as_raw(), &mut sam) != 0 || sam.is_null() {
            return None;
        }
        let sam = InterfaceImpl::from_raw(sam);
        let status = &*(*sam.as_raw()).pVtbl.cast::<Sam>();
        let mut supported = 0;
        if (status.supported)(sam.as_raw(), &mut supported) != 0 {
            return None;
        }
        if supported == 0 {
            return Some("Smart Access Memory не поддерживается");
        }
        let mut enabled = 0;
        if (status.enabled)(sam.as_raw(), &mut enabled) != 0 {
            return None;
        }
        Some(if enabled != 0 {
            "Включён"
        } else {
            "Выключен"
        })
    }
}
