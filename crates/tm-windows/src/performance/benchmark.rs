use std::{
    mem::{offset_of, size_of},
    sync::atomic::AtomicBool,
};
pub use tm_core::membench::{Failure, Mode, ResultRow, Update};
use windows_sys::Win32::System::{Kernel::PROCESSOR_NUMBER, SystemInformation::*, Threading::*};
pub fn available_bytes() -> Option<u64> {
    let mut s = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    (unsafe { GlobalMemoryStatusEx(&mut s) } != 0).then_some(s.ullAvailPhys)
}
struct Pin(GROUP_AFFINITY);
impl Drop for Pin {
    fn drop(&mut self) {
        unsafe {
            SetThreadGroupAffinity(GetCurrentThread(), &self.0, std::ptr::null_mut());
        }
    }
}
fn pin() -> Option<(Pin, PROCESSOR_NUMBER)> {
    let mut p = PROCESSOR_NUMBER::default();
    unsafe { GetCurrentProcessorNumberEx(&mut p) };
    let a = GROUP_AFFINITY {
        Mask: 1usize.checked_shl(p.Number.into())?,
        Group: p.Group,
        ..Default::default()
    };
    let mut old = Default::default();
    (unsafe { SetThreadGroupAffinity(GetCurrentThread(), &a, &mut old) } != 0)
        .then(|| (Pin(old), p))
}
fn local_caches(p: &PROCESSOR_NUMBER) -> ([Option<usize>; 3], usize) {
    let mut levels = [None; 3];
    let mut line = 64;
    let mut len = 0;
    unsafe { GetLogicalProcessorInformationEx(RelationCache, std::ptr::null_mut(), &mut len) };
    if !(8..=16_777_216).contains(&len) {
        return (levels, line);
    }
    let mut buf = vec![0u64; (len as usize).div_ceil(8)];
    if unsafe { GetLogicalProcessorInformationEx(RelationCache, buf.as_mut_ptr().cast(), &mut len) }
        == 0
        || len as usize > 8 * buf.len()
    {
        return (levels, line);
    }
    let mut data = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), len as usize) };
    while data.len() >= 8 {
        let n = u32::from_le_bytes(data[4..8].try_into().unwrap()) as usize;
        if n < 8 + size_of::<CACHE_RELATIONSHIP>() || n > data.len() {
            break;
        }
        let r = &data[8..n];
        data = &data[n..];
        let c = unsafe { r.as_ptr().cast::<CACHE_RELATIONSHIP>().read_unaligned() };
        if !(1..=3).contains(&c.Level) || !(c.Type == CacheData || c.Type == CacheUnified) {
            continue;
        }
        let groups = r[offset_of!(CACHE_RELATIONSHIP, Anonymous)..]
            .as_chunks::<{ size_of::<GROUP_AFFINITY>() }>()
            .0
            .iter()
            .take(usize::from(c.GroupCount.max(1)));
        if groups
            .map(|g| unsafe { g.as_ptr().cast::<GROUP_AFFINITY>().read_unaligned() })
            .any(|g| g.Group == p.Group && g.Mask & (1usize << p.Number) != 0)
        {
            levels[c.Level as usize - 1] = Some(c.CacheSize as usize);
            if c.LineSize > 0 {
                line = usize::from(c.LineSize);
            }
        }
    }
    (levels, line)
}
/// Called on the dedicated benchmark worker. Keep the working sets local to its actual core/CCD.
pub fn run(
    mode: Mode,
    mib: usize,
    stop: &AtomicBool,
    notify: impl FnMut(Update),
) -> Result<(), Failure> {
    let bytes = mib
        .checked_mul(1 << 20)
        .filter(|_| (1..=1024).contains(&mib))
        .ok_or(Failure::Memory)?;
    if available_bytes().is_none_or(|n| bytes as u64 > n / 4) {
        return Err(Failure::Memory);
    }
    let bound = pin();
    let (caches, line_bytes) = bound
        .as_ref()
        .map(|(_, p)| local_caches(p))
        .unwrap_or(([None; 3], 64));
    tm_core::membench::run(
        tm_core::membench::Config {
            mode,
            memory_bytes: bytes,
            caches,
            line_bytes,
        },
        stop,
        notify,
    )
}
