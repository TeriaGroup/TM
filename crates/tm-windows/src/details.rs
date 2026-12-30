//! Process counters and identities used by the three process-oriented views.
pub mod activity;
pub mod affinity;
pub mod cpu_load;
mod disks;
pub mod extra;
pub mod gpu_preference;
mod metadata;
mod page_state;
mod system;
pub(crate) use metadata::{version, version_fields};
mod network;
pub mod virtualization;
mod waits;
pub use waits::wait_chain;
pub mod actions;

use crate::{logical_cpus, open_process, process_times};
use std::{
    collections::{HashMap, HashSet},
    io,
    mem::size_of,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    time::{Duration, Instant},
};
use tm_core::{ProcessKey, ProcessReading, Sampler};

use windows_sys::Win32::{
    Foundation::*,
    System::{Diagnostics::ToolHelp::*, RemoteDesktop::ProcessIdToSessionId, Threading::*},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    App,
    Background,
    Windows,
}

#[derive(Clone, Debug)]
pub struct Record {
    pub activity: activity::Activity,
    /// An identity from a system counter alone does not grant process control.
    pub observed_only: bool,
    pub extra: extra::Extra,
    pub key: ProcessKey,
    pub parent: u32,
    pub name: String,
    pub display_name: String,
    pub path: Option<String>,
    pub group: Group,
    pub user: String,
    pub session: u32,
    pub threads: u32,
    pub handles: Option<u32>,
    pub cpu: Option<f64>,
    pub memory: Option<u64>,
    pub disk_bps: Option<f64>,
    pub disk_delta: Option<u64>,
    pub network_bps: Option<f64>,
    pub efficiency: Option<bool>,
    pub priority: Option<u32>,
    pub description: String,
    pub cpu_ticks: Option<u64>,
    pub publisher: String,
    pub sample_seconds: Option<f64>,
    pub graphics: std::sync::Arc<crate::performance::ProcessAccelerators>,
}

pub(crate) fn entries() -> io::Result<Vec<PROCESSENTRY32W>> {
    let raw = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if raw == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    let snap = unsafe { OwnedHandle::from_raw_handle(raw) };
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut rows = Vec::new();
    let mut ok = unsafe { Process32FirstW(snap.as_raw_handle(), &mut entry) };
    while ok != 0 {
        rows.push(entry);
        ok = unsafe { Process32NextW(snap.as_raw_handle(), &mut entry) };
    }
    let e = io::Error::last_os_error();
    if e.raw_os_error() == Some(ERROR_NO_MORE_FILES as i32) {
        Ok(rows)
    } else {
        Err(e)
    }
}

pub(crate) fn path(handle: &OwnedHandle) -> Option<String> {
    Some(String::from_utf16_lossy(&path_wide(handle)?))
}
fn path_wide(handle: &OwnedHandle) -> Option<Vec<u16>> {
    let mut buf = vec![0u16; 512];
    loop {
        let mut len = buf.len() as u32;
        if unsafe {
            QueryFullProcessImageNameW(handle.as_raw_handle(), 0, buf.as_mut_ptr(), &mut len)
        } != 0
        {
            buf.truncate(len as usize);
            return Some(buf);
        }
        if io::Error::last_os_error().raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER as i32)
            || buf.len() >= 32768
        {
            return None;
        }
        buf.resize(buf.len() * 2, 0);
    }
}

struct Identity {
    path: Option<String>,
    name: String,
    user: String,
    session: u32,
}

#[derive(Default)]
pub struct Collector {
    native: system::Reader,
    baselines: HashMap<ProcessKey, activity::Baseline>,
    sampler: Sampler,
    identities: HashMap<ProcessKey, Identity>,
    versions: HashMap<String, (String, String)>,
    disk: Option<disks::DiskSampler>,
    disk_retry: Option<Instant>,
    network: network::Reader,
    inspect_paging: bool,
    paging_wait: Option<Instant>,
    page_state: page_state::Scanner,
    last: Option<Instant>,
}

/// A stopped consumer invalidates its counters immediately, even during backoff.
fn refresh_trace<T>(
    trace: &mut Option<T>,
    attempted: &mut Option<Instant>,
    now: Instant,
    is_live: impl FnOnce(&T) -> bool,
    start: impl FnOnce() -> Option<T>,
) -> bool {
    if trace.as_ref().is_some_and(is_live) {
        return false;
    }
    drop(trace.take());
    if attempted.is_some_and(|at| now.saturating_duration_since(at) < Duration::from_secs(30)) {
        return false;
    }
    *attempted = Some(now);
    *trace = start();
    trace.is_some()
}

#[cfg(test)]
mod trace_tests {
    use super::*;
    #[test]
    fn failed_trace_is_removed_immediately_and_only_restarted_after_backoff() {
        let now = Instant::now();
        let after = |seconds| now + Duration::from_secs(seconds);
        let mut trace = None;
        let mut attempted = None;
        assert!(!refresh_trace(
            &mut trace,
            &mut attempted,
            now,
            |v| *v,
            || None
        ));
        assert!(!refresh_trace(
            &mut trace,
            &mut attempted,
            after(29),
            |v| *v,
            || panic!("too early")
        ));
        assert!(refresh_trace(
            &mut trace,
            &mut attempted,
            after(30),
            |v| *v,
            || Some(true)
        ));
        assert!(!refresh_trace(
            &mut trace,
            &mut attempted,
            after(31),
            |v| *v,
            || panic!("healthy")
        ));
        trace = Some(false);
        assert!(!refresh_trace(
            &mut trace,
            &mut attempted,
            after(32),
            |v| *v,
            || panic!("too early")
        ));
        assert!(trace.is_none());
        assert!(refresh_trace(
            &mut trace,
            &mut attempted,
            after(60),
            |v| *v,
            || Some(true)
        ));
    }
}

impl Collector {
    pub fn inspect_paging(&mut self, enabled: bool) {
        if !enabled {
            self.page_state.stop();
        }
        self.inspect_paging = enabled;
    }
    pub fn sample_with_paging(
        &mut self,
        snapshot: &mut crate::performance::Snapshot,
    ) -> io::Result<Vec<Record>> {
        let mut rows = self.sample_inner(Some(&snapshot.paging), network::ENDPOINT)?;
        for r in &mut rows {
            if let Some(a) = snapshot.accelerators.process(r.key) {
                r.graphics.clone_from(a);
            }
        }
        if let Some(ws) = rows
            .iter()
            .find(|r| r.name.eq_ignore_ascii_case("Memory Compression"))
            .and_then(|r| r.extra.working_set)
            .filter(|v| *v > 0)
        {
            snapshot.paging.compressed_ram = Some(ws);
            if let Some(store) = &mut snapshot.paging.compression {
                store.ram_used = ws;
            }
        }
        snapshot.paging.processes = rows
            .iter()
            .map(|r| crate::performance::paging::ProcessMemory {
                name: r.name.clone(),
                key: r.key,
                commit: r.extra.private_commit(),
                private_ws: r.extra.private_working_set,
                page_io: None,
                breakdown: None,
            })
            .collect();
        if let Some(s) = &mut self.disk {
            s.page_rates(&mut snapshot.paging);
        }
        if self.inspect_paging
            && snapshot.paging.io == crate::performance::paging::IoStatus::Unavailable
        {
            disks::publication::sample(&mut snapshot.paging, &mut self.paging_wait);
        } else {
            self.paging_wait = None;
        }
        if self.inspect_paging {
            const MIN_SCAN_DIFF: u64 = 64 * 1024;
            let targets: Vec<ProcessKey> = snapshot
                .paging
                .processes
                .iter()
                .filter(|pm| {
                    pm.breakdown.is_none()
                        && pm.key.pid > 4
                        && !pm.name.eq_ignore_ascii_case("Memory Compression")
                        && pm
                            .commit
                            .unwrap_or(0)
                            .saturating_sub(pm.private_ws.unwrap_or(0))
                            >= MIN_SCAN_DIFF
                })
                .map(|pm| pm.key)
                .collect();
            self.page_state.update_targets(targets);
            for pm in &mut snapshot.paging.processes {
                if pm.breakdown.is_some() || pm.name.eq_ignore_ascii_case("Memory Compression") {
                    continue;
                }
                if let Some(bd) = self.page_state.get(pm.key) {
                    pm.breakdown = Some(bd);
                } else if let (Some(c), Some(w)) = (pm.commit, pm.private_ws)
                    && c.saturating_sub(w) < MIN_SCAN_DIFF
                {
                    pm.breakdown = Some(crate::performance::paging::ProcessPageBreakdown {
                        active_ram: w,
                        standby_ram: 0,
                        backed_out: 0,
                        reserve: c.saturating_sub(w),
                    });
                }
            }
        }
        snapshot.paging.processes.sort_unstable_by(|a, b| {
            let io = |p: &crate::performance::paging::ProcessMemory| {
                p.page_io.map_or(0., |r| r.read + r.write)
            };
            io(b)
                .total_cmp(&io(a))
                .then(b.commit.cmp(&a.commit))
                .then(a.key.pid.cmp(&b.key.pid))
        });
        if let Some(r) = snapshot.resources.iter_mut().find(|r| r.key == "ram") {
            let rates = snapshot.paging.rates();
            for s in &mut r.series {
                match s.key.as_str() {
                    "pf-read" => s.value = rates.map(|v| v.read),
                    "pf-write" => s.value = rates.map(|v| v.write),
                    _ => {}
                }
            }
        }
        Ok(rows)
    }
    pub fn sample(&mut self) -> io::Result<Vec<Record>> {
        self.sample_inner(None, network::ENDPOINT)
    }
    #[cfg(test)]
    pub(crate) fn sample_with_network_endpoint(
        &mut self,
        endpoint: &str,
    ) -> io::Result<Vec<Record>> {
        self.sample_inner(None, endpoint)
    }
    fn sample_inner(
        &mut self,
        paging: Option<&crate::performance::paging::Paging>,
        network_endpoint: &str,
    ) -> io::Result<Vec<Record>> {
        let now = Instant::now();
        let entries = match self.native.read() {
            Some(rows) => rows,
            None => entries()?
                .into_iter()
                .map(|e| system::Seed {
                    pid: e.th32ProcessID,
                    parent: e.th32ParentProcessID,
                    threads: e.cntThreads,
                    priority: e.pcPriClassBase,
                    name: crate::performance::wide_text(&e.szExeFile),
                    stats: None,
                })
                .collect(),
        };
        refresh_trace(
            &mut self.disk,
            &mut self.disk_retry,
            now,
            disks::DiskSampler::is_live,
            || disks::DiskSampler::start(paging),
        );
        if let (Some(s), Some(p)) = (&mut self.disk, paging) {
            s.watch(p);
        }
        let new_disk = self.disk.as_mut().is_some_and(|s| s.poll());
        let windows = metadata::windows();
        let win_prefix = std::env::var("SystemRoot")
            .unwrap_or_else(|_| r"C:\Windows".into())
            .to_lowercase()
            + "\\";
        let dt = self
            .last
            .map(|t| now.duration_since(t))
            .filter(|d| !d.is_zero() && *d <= crate::performance::paging::MAX_RATE_GAP);
        if dt.is_none() {
            self.sampler = Default::default();
        }
        let elapsed = dt.map(|d| d.as_secs_f64());
        let previous = std::mem::take(&mut self.baselines);
        let network = self.network.sample(network_endpoint);
        let mut rows = Vec::with_capacity(entries.len());
        let no_graphics = std::sync::Arc::default();
        let mut readings = Vec::with_capacity(entries.len());
        let mut seen = HashSet::new();
        for e in entries {
            let pid = e.pid;
            let h = open_process(pid, PROCESS_QUERY_LIMITED_INFORMATION).ok();
            let t = h.as_ref().and_then(|h| process_times(h).ok());
            let raw = e.stats.as_ref();
            let stamp = raw.and_then(|s| s.created);
            if let (Some(a), Some(b)) = (stamp, t.as_ref())
                && a != b.created_at
            {
                continue;
            }
            let raw = raw.filter(|_| stamp.is_some() || t.is_none());
            let key = ProcessKey {
                pid,
                created_at: t
                    .as_ref()
                    .map(|t| t.created_at)
                    .or(stamp)
                    .filter(|v| *v > 0),
            };
            let exe = if pid == 0 {
                "Бездействие системы".to_owned()
            } else if e.name.is_empty() {
                format!("PID {pid}")
            } else {
                e.name
            };
            // Cache only resolved process instances. Re-query protected PIDs every time.
            let before = previous.get(&key).filter(|_| key.created_at.is_some());
            let load = || {
                let path = h.as_ref().and_then(path);
                let name = path
                    .as_ref()
                    .and_then(|p| std::path::Path::new(p).file_name())
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or(exe);
                let session = raw.map(|s| s.session).unwrap_or_else(|| {
                    let mut value = u32::MAX;
                    unsafe { ProcessIdToSessionId(pid, &mut value) };
                    value
                });
                Identity {
                    path,
                    name,
                    user: h.as_ref().and_then(metadata::owner).unwrap_or_default(),
                    session,
                }
            };
            let temporary;
            let id = if t.is_some() && key.created_at.is_some() {
                self.identities.entry(key).or_insert_with(load)
            } else {
                temporary = load();
                &temporary
            };
            let observed_only = t.is_none() || id.path.is_none() || key.created_at.is_none();
            let version = id
                .path
                .as_ref()
                .map(|p| {
                    self.versions
                        .entry(p.clone())
                        .or_insert_with(|| metadata::version(p))
                        .clone()
                })
                .unwrap_or_default();
            let group = if windows.contains_key(&pid) {
                Group::App
            } else if pid <= 4
                || id
                    .path
                    .as_ref()
                    .is_some_and(|p| p.to_lowercase().starts_with(&win_prefix))
            {
                Group::Windows
            } else {
                Group::Background
            };
            let cpu_ticks = raw
                .and_then(|s| s.kernel?.checked_add(s.user?))
                .or_else(|| t.map(|v| v.cpu));
            let mut extra = h.as_ref().map(extra::collect).unwrap_or_default();
            if let Some(s) = raw {
                extra.use_snapshot(s);
            }
            extra.base_priority = Some(e.priority);
            let memory = extra.private_working_set;
            let priority = h.as_ref().and_then(|h| {
                let p = unsafe { GetPriorityClass(h.as_raw_handle()) };
                (p != 0).then_some(p)
            });
            let handles = raw.map(|s| s.handles).or_else(|| {
                h.as_ref().and_then(|h| {
                    let mut n = 0;
                    (unsafe { GetProcessHandleCount(h.as_raw_handle(), &mut n) } != 0).then_some(n)
                })
            });
            let display_name = if version.0.is_empty() {
                id.name.clone()
            } else {
                version.0.clone()
            };
            let current = activity::Baseline {
                disk: raw.and_then(|s| s.disk),
                io: raw.and_then(|s| s.io).or_else(|| extra.io_counts()),
            };
            let native = activity::interval(current.disk, before.and_then(|p| p.disk), dt);
            let etw = || {
                if new_disk && before.is_some() && dt.is_some() {
                    self.disk.as_ref()?.measured(key)
                } else {
                    None
                }
            };
            let (source, disk) = if let Some(v) = native {
                (activity::DiskSource::System, Some(v))
            } else if let Some(v) = etw() {
                (activity::DiskSource::Etw, Some(v))
            } else if key.created_at.is_some()
                && ((current.disk.is_some()
                    && (dt.is_none() || before.and_then(|p| p.disk).is_none()))
                    || (self.disk.is_some() && (dt.is_none() || before.is_none())))
            {
                (activity::DiskSource::Waiting, None)
            } else {
                (activity::DiskSource::Unavailable, None)
            };
            let activity = activity::Activity {
                source,
                disk: disk.map(|(_, r)| r),
                io: activity::interval(current.io, before.and_then(|p| p.io), dt).map(|(_, r)| r),
                network_trace: network.is_some(),
            };
            let disk_bps = activity.disk.map(activity::Rates::bytes);
            let disk_delta = disk.map(|(counts, _)| counts.bytes());
            if key.created_at.is_some() {
                self.baselines.insert(key, current);
            }
            let network_bps = network.as_ref().and_then(|interval| interval.rate(key));
            readings.push(ProcessReading {
                key,
                name: id.name.clone(),
                cpu_ticks,
                memory_bytes: memory,
            });
            rows.push(Record {
                observed_only,
                activity,
                key,
                extra,
                parent: e.parent,
                name: id.name.clone(),
                display_name,
                path: id.path.clone(),
                group,
                user: id.user.clone(),
                session: id.session,
                threads: e.threads,
                handles,
                cpu: None,
                memory,
                disk_bps,
                disk_delta,
                network_bps,
                efficiency: h.as_ref().and_then(actions::efficiency),
                priority,
                description: version.0,
                cpu_ticks,
                publisher: version.1,
                sample_seconds: elapsed,
                graphics: std::sync::Arc::clone(&no_graphics),
            });
            seen.insert(key);
        }
        for (row, computed) in
            rows.iter_mut()
                .zip(self.sampler.update(readings, now, logical_cpus()))
        {
            row.cpu = computed.cpu_percent;
        }
        self.last = Some(now);

        self.identities.retain(|key, _| seen.contains(key));
        let live_paths: HashSet<_> = self
            .identities
            .values()
            .filter_map(|id| id.path.as_deref())
            .collect();
        self.versions
            .retain(|path, _| live_paths.contains(path.as_str()));
        Ok(rows)
    }
}
