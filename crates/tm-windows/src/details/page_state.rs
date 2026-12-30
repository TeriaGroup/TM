//! Background per-process working-set page classification using
//! `VirtualQueryEx` + `K32QueryWorkingSetEx`. Uses only `PROCESS_QUERY_INFORMATION`
//! (never `PROCESS_VM_READ`) and reads zero bytes of process memory contents.
use crate::performance::paging::ProcessPageBreakdown;
use std::{
    collections::HashMap,
    ffi::c_void,
    mem::size_of,
    os::windows::io::AsRawHandle,
    sync::{Arc, Condvar, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use tm_core::ProcessKey;
use windows_sys::Win32::System::{
    Memory::{MEM_COMMIT, MEM_PRIVATE, MEMORY_BASIC_INFORMATION, VirtualQueryEx},
    ProcessStatus::{K32QueryWorkingSetEx, PSAPI_WORKING_SET_EX_INFORMATION},
    SystemInformation::{GetSystemInfo, SYSTEM_INFO},
    Threading::{
        GetCurrentThread, PROCESS_QUERY_INFORMATION, SetThreadPriority,
        THREAD_PRIORITY_BELOW_NORMAL,
    },
};

const BATCH_PAGES: usize = 4096;
const SCAN_INTERVAL: Duration = Duration::from_secs(3);

/// Classifies one `PSAPI_WORKING_SET_EX_BLOCK.Flags` value into active RAM,
/// standby/modified RAM, backed-out (compressed or pagefile), or untouched reserve.
pub(super) fn classify_working_set_attr(
    attrs: usize,
    page_size: u64,
    out: &mut ProcessPageBreakdown,
) {
    if attrs & 1 != 0 {
        out.active_ram = out.active_ram.saturating_add(page_size);
    } else {
        match (attrs >> 22) & 3 {
            1 => out.standby_ram = out.standby_ram.saturating_add(page_size),
            2 => out.backed_out = out.backed_out.saturating_add(page_size),
            _ => out.reserve = out.reserve.saturating_add(page_size),
        }
    }
}

fn system_page_size() -> u64 {
    let mut info = SYSTEM_INFO::default();
    unsafe {
        GetSystemInfo(&mut info);
    }
    let ps = u64::from(info.dwPageSize);
    if ps >= 4096 && ps.is_power_of_two() {
        ps
    } else {
        4096
    }
}

pub(super) fn scan_process(
    key: ProcessKey,
    page_size: u64,
    batch: &mut Vec<PSAPI_WORKING_SET_EX_INFORMATION>,
) -> Option<ProcessPageBreakdown> {
    let h = crate::open_process(key.pid, PROCESS_QUERY_INFORMATION).ok()?;
    if let Some(born) = key.created_at {
        let times = crate::process_times(&h).ok()?;
        if times.created_at != born {
            return None;
        }
    }
    if batch.len() < BATCH_PAGES {
        batch.resize(BATCH_PAGES, unsafe { std::mem::zeroed() });
    }
    let raw = h.as_raw_handle();
    let mut out = ProcessPageBreakdown::default();
    let mut addr = 0usize;
    let mut mbi = MEMORY_BASIC_INFORMATION::default();
    let mbi_size = size_of::<MEMORY_BASIC_INFORMATION>();
    loop {
        let queried = unsafe { VirtualQueryEx(raw, addr as *const c_void, &mut mbi, mbi_size) };
        if queried == 0 {
            break;
        }
        let base = mbi.BaseAddress as usize;
        let region = mbi.RegionSize;
        if region == 0 {
            break;
        }
        let Some(next) = base.checked_add(region) else {
            break;
        };
        if mbi.State == MEM_COMMIT && mbi.Type == MEM_PRIVATE && page_size > 0 {
            let pages = region / page_size as usize;
            let mut offset = 0usize;
            while offset < pages {
                let n = (pages - offset).min(BATCH_PAGES);
                for (i, slot) in batch[..n].iter_mut().enumerate() {
                    slot.VirtualAddress = (base + (offset + i) * page_size as usize) as *mut c_void;
                    slot.VirtualAttributes.Flags = 0;
                }
                let ok = unsafe {
                    K32QueryWorkingSetEx(
                        raw,
                        batch.as_mut_ptr().cast(),
                        (n * size_of::<PSAPI_WORKING_SET_EX_INFORMATION>()) as u32,
                    )
                };
                if ok != 0 {
                    for slot in &batch[..n] {
                        let attrs = unsafe { slot.VirtualAttributes.Flags };
                        classify_working_set_attr(attrs, page_size, &mut out);
                    }
                } else {
                    return None;
                }
                offset += n;
            }
        }
        if next <= addr {
            break;
        }
        addr = next;
    }
    Some(out)
}

#[derive(Default)]
struct Shared {
    pending_targets: Option<Vec<ProcessKey>>,
    results: HashMap<ProcessKey, ProcessPageBreakdown>,
    stop: bool,
}

#[derive(Default)]
pub(super) struct Scanner {
    shared: Arc<(Mutex<Shared>, Condvar)>,
    worker: Option<JoinHandle<()>>,
    last_enqueue: Option<Instant>,
}

impl Scanner {
    fn ensure_started(&mut self) {
        if self.worker.is_some() {
            return;
        }
        let shared = Arc::clone(&self.shared);
        let handle = thread::Builder::new()
            .name("page-state-scan".into())
            .spawn(move || {
                unsafe {
                    SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
                }
                let page_size = system_page_size();
                let mut batch: Vec<PSAPI_WORKING_SET_EX_INFORMATION> =
                    Vec::with_capacity(BATCH_PAGES);
                loop {
                    let targets = {
                        let (lock, cv) = &*shared;
                        let mut guard = match lock.lock() {
                            Ok(g) => g,
                            Err(_) => return,
                        };
                        while guard.pending_targets.is_none() && !guard.stop {
                            guard = match cv.wait(guard) {
                                Ok(g) => g,
                                Err(_) => return,
                            };
                        }
                        if guard.stop {
                            return;
                        }
                        guard.pending_targets.take().unwrap_or_default()
                    };
                    let mut next_results = HashMap::with_capacity(targets.len());
                    for key in targets {
                        if let Ok(guard) = shared.0.lock()
                            && guard.stop
                        {
                            return;
                        }
                        if let Some(bd) = scan_process(key, page_size, &mut batch) {
                            next_results.insert(key, bd);
                        }
                    }
                    if let Ok(mut guard) = shared.0.lock()
                        && !guard.stop
                    {
                        guard.results = next_results;
                    }
                }
            })
            .ok();
        self.worker = handle;
    }

    pub(super) fn update_targets(&mut self, targets: Vec<ProcessKey>) {
        if targets.is_empty() {
            return;
        }
        let now = Instant::now();
        if self
            .last_enqueue
            .is_some_and(|prev| now.saturating_duration_since(prev) < SCAN_INTERVAL)
        {
            return;
        }
        self.ensure_started();
        if let Ok(mut guard) = self.shared.0.lock() {
            if guard.pending_targets.is_none() {
                guard.pending_targets = Some(targets);
                self.last_enqueue = Some(now);
                self.shared.1.notify_one();
            }
        }
    }

    pub(super) fn get(&self, key: ProcessKey) -> Option<ProcessPageBreakdown> {
        self.shared
            .0
            .try_lock()
            .ok()
            .and_then(|g| g.results.get(&key).copied())
    }

    pub(super) fn snapshot(&self) -> HashMap<ProcessKey, ProcessPageBreakdown> {
        self.shared
            .0
            .try_lock()
            .ok()
            .map(|g| g.results.clone())
            .unwrap_or_default()
    }

    pub(super) fn stop(&mut self) {
        if let Ok(mut guard) = self.shared.0.lock() {
            guard.stop = true;
            guard.pending_targets = None;
            guard.results.clear();
            self.shared.1.notify_all();
        }
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
        if let Ok(mut guard) = self.shared.0.lock() {
            guard.stop = false;
        }
        self.last_enqueue = None;
    }
}

impl Drop for Scanner {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_working_set_attr_maps_all_location_states() {
        let mut bd = ProcessPageBreakdown::default();
        // Valid = 1 -> active RAM regardless of upper bits.
        classify_working_set_attr(0x0080_0001, 4096, &mut bd);
        // Invalid, Location = 0 -> untouched reserve.
        classify_working_set_attr(0x0000_0000, 4096, &mut bd);
        // Invalid, Location = 1 -> standby/modified RAM.
        classify_working_set_attr(0x0040_0000, 4096, &mut bd);
        // Invalid, Location = 2 -> compressed store or pagefile.sys.
        classify_working_set_attr(0x0080_0000, 4096, &mut bd);
        // Invalid, Location = 3 -> reserved/unknown -> reserve.
        classify_working_set_attr(0x00C0_0000, 4096, &mut bd);
        assert_eq!(bd.active_ram, 4096);
        assert_eq!(bd.standby_ram, 4096);
        assert_eq!(bd.backed_out, 4096);
        assert_eq!(bd.reserve, 8192);
    }

    #[test]
    fn scan_self_process_succeeds_with_active_ram() {
        let key = ProcessKey {
            pid: std::process::id(),
            created_at: None,
        };
        let mut batch = Vec::new();
        let bd = scan_process(key, system_page_size(), &mut batch).expect("scan self");
        assert!(bd.active_ram > 0);
    }
}
