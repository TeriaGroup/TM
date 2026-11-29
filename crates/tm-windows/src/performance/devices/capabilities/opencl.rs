use super::{IDXGIAdapter1, system_library};
use libloading::os::windows::Library;
use std::{
    ffi::{CStr, c_void},
    ptr::null_mut,
};
use windows::core::Interface;

type Handle = *mut c_void;
type Platforms = unsafe extern "system" fn(u32, *mut Handle, *mut u32) -> i32;
type Devices = unsafe extern "system" fn(Handle, u64, u32, *mut Handle, *mut u32) -> i32;
type Info = unsafe extern "system" fn(Handle, u32, usize, *mut c_void, *mut usize) -> i32;
type Extension = unsafe extern "system" fn(Handle, *const i8) -> Handle;
type FromDxgi =
    unsafe extern "system" fn(Handle, u32, Handle, u32, u32, *mut Handle, *mut u32) -> i32;

pub(super) struct OpenCl {
    _lib: Library,
    platforms: Vec<Handle>,
    devices: Devices,
    info: Info,
    extension: Option<Extension>,
}
impl OpenCl {
    pub(super) fn open() -> Option<Self> {
        let lib = system_library("OpenCL.dll")?;
        unsafe {
            let list = lib.get::<Platforms>(b"clGetPlatformIDs").ok()?;
            let mut platforms = [null_mut(); 32];
            let mut count = 0;
            if list(32, platforms.as_mut_ptr(), &mut count) != 0 {
                return None;
            }
            Some(Self {
                platforms: platforms.get(..count as usize)?.to_vec(),
                devices: *lib.get(b"clGetDeviceIDs").ok()?,
                info: *lib.get(b"clGetDeviceInfo").ok()?,
                extension: lib
                    .get(b"clGetExtensionFunctionAddressForPlatform")
                    .ok()
                    .map(|s| *s),
                _lib: lib,
            })
        }
    }
    pub(super) fn version(&self, luid: u64, dxgi: Option<&IDXGIAdapter1>) -> Option<String> {
        let mut found = None;
        for &platform in self.platforms.iter().filter(|p| !p.is_null()) {
            let mut devices = [null_mut(); 64];
            let mut count = 0;
            unsafe {
                if (self.devices)(platform, 1 << 2, 64, devices.as_mut_ptr(), &mut count) != 0 {
                    continue;
                }
                let devices = devices.get(..count as usize)?;
                let interop = self.interop(platform, dxgi);
                for &dev in devices.iter().filter(|d| !d.is_null()) {
                    // cl_khr_device_uuid. Older drivers can instead identify their preferred
                    // OpenCL device for this exact IDXGIAdapter using cl_khr_d3d11_sharing.
                    let mut valid = 0u32;
                    let mut id = 0u64;
                    let matches =
                        if (self.info)(dev, 0x106c, 4, (&raw mut valid).cast(), null_mut()) == 0
                            && valid == 1
                        {
                            (self.info)(dev, 0x106d, 8, (&raw mut id).cast(), null_mut()) == 0
                                && id == luid
                        } else {
                            Some(dev) == interop
                        };
                    if matches {
                        let mut bytes = [0u8; 256];
                        if (self.info)(
                            dev,
                            0x102f,
                            bytes.len(),
                            bytes.as_mut_ptr().cast(),
                            null_mut(),
                        ) == 0
                            && let Ok(text) = CStr::from_bytes_until_nul(&bytes)
                            && let Some(version) = text
                                .to_str()
                                .ok()
                                .and_then(|v| v.strip_prefix("OpenCL "))
                                .and_then(|v| v.split_whitespace().next())
                        {
                            if found.replace(version.to_owned()).is_some() {
                                return None;
                            }
                        }
                    }
                }
            }
        }
        found
    }
    fn interop(&self, platform: Handle, dxgi: Option<&IDXGIAdapter1>) -> Option<Handle> {
        let a = dxgi?;
        unsafe {
            let ptr = (self.extension?)(platform, c"clGetDeviceIDsFromD3D11KHR".as_ptr());
            if ptr.is_null() {
                return None;
            }
            let get = std::mem::transmute::<Handle, FromDxgi>(ptr);
            let mut dev = null_mut();
            let mut count = 0;
            (get(
                platform,
                0x401a,
                a.as_raw(),
                0x401b,
                1,
                &mut dev,
                &mut count,
            ) == 0
                && count == 1
                && !dev.is_null())
            .then_some(dev)
        }
    }
}
