use std::{
    mem::{offset_of, size_of},
    sync::atomic::AtomicBool,
};
pub use tm_core::membench::{Failure, Mode, Operation, ResultRow, Update};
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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkerCpu {
    pub group: u16,
    pub number: u8,
}
#[derive(Clone, Copy, Debug)]
pub struct Placement {
    pub cpu: Option<WorkerCpu>,
    /// Capacity of each data or unified cache visible to the reference logical CPU.
    pub caches: [Option<usize>; 3],
    pub largest_cache: Option<usize>,
}
fn pin_to(cpu: WorkerCpu) -> Option<(Pin, PROCESSOR_NUMBER)> {
    let p = PROCESSOR_NUMBER {
        Group: cpu.group,
        Number: cpu.number,
        ..Default::default()
    };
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
/// Reserve at most a quarter of currently available physical memory. Rechecked by the worker.
pub fn fits(mib: usize, available: Option<u64>) -> bool {
    (1..=1024).contains(&mib) && available.is_some_and(|n| ((mib as u64) << 20) <= n / 4)
}
pub fn run(
    mode: Mode,
    mib: usize,
    stop: &AtomicBool,
    notify: impl FnMut(Update),
) -> Result<(), Failure> {
    run_on(mode, mib, None, stop, |_| {}, notify)
}
pub fn run_on(
    mode: Mode,
    mib: usize,
    preferred: Option<WorkerCpu>,
    stop: &AtomicBool,
    placed: impl FnOnce(Placement),
    notify: impl FnMut(Update),
) -> Result<(), Failure> {
    run_threaded(mode, mib, 1, preferred, stop, placed, notify)
}
pub fn parallelism() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get().min(64))
}
pub fn run_threaded(
    mode: Mode,
    mib: usize,
    threads: usize,
    preferred: Option<WorkerCpu>,
    stop: &AtomicBool,
    placed: impl FnOnce(Placement),
    notify: impl FnMut(Update),
) -> Result<(), Failure> {
    if !(1..=parallelism()).contains(&threads) {
        return Err(Failure::Worker);
    }
    if !fits(mib, available_bytes()) {
        return Err(Failure::Memory);
    }
    let mut current = PROCESSOR_NUMBER::default();
    unsafe { GetCurrentProcessorNumberEx(&mut current) };
    let bound = (threads == 1)
        .then(|| {
            preferred.and_then(pin_to).or_else(|| {
                pin_to(WorkerCpu {
                    group: current.Group,
                    number: current.Number,
                })
            })
        })
        .flatten();
    let (caches, line_bytes) = bound
        .as_ref()
        .map(|(_, p)| local_caches(p))
        .unwrap_or_else(|| {
            if threads > 1 {
                local_caches(&current)
            } else {
                ([None; 3], 64)
            }
        });
    placed(Placement {
        caches,
        cpu: bound.as_ref().map(|(_, p)| WorkerCpu {
            group: p.Group,
            number: p.Number,
        }),
        largest_cache: caches.into_iter().flatten().filter(|&n| n != 0).max(),
    });
    tm_core::membench::run_with_threads(
        tm_core::membench::Config {
            mode,
            memory_bytes: mib << 20,
            caches,
            line_bytes,
        },
        threads,
        stop,
        notify,
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preflight_and_worker_share_the_inclusive_memory_budget() {
        assert!(fits(64, Some(256 << 20)));
        assert!(!fits(64, Some((256 << 20) - 1)));
        assert!(!fits(64, None));
        assert!(!fits(usize::MAX, Some(u64::MAX)));
    }
}
