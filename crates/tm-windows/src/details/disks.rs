//! Physical-disk read/write completions. The completion header may belong to a
//! system thread; only the payload's issuing TID is used for attribution.
mod page_io;
pub(super) mod publication;
use super::activity::Counts;
use crate::performance::paging::Paging;
use ferrisetw::{
    native::EvntraceNativeError,
    parser::{Parser, Pointer},
    provider::{
        Provider,
        kernel_providers::{
            DISK_FILE_IO_PROVIDER, DISK_IO_PROVIDER, FILE_IO_PROVIDER, KernelProvider,
            THREAD_PROVIDER,
        },
    },
    trace::{
        KernelTrace, LoggingMode, TraceError, TraceProperties, TraceTrait, stop_trace_by_name,
    },
};
use std::{
    collections::HashMap,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime},
};
use tm_core::ProcessKey;
use windows_sys::Win32::{Foundation::FILETIME, System::Threading::*};

// Thread/start and process creation timestamps use Windows FILETIME ticks. The
// ferrisetw session processes converted event times, without RAW_TIMESTAMP.
#[derive(Clone, Copy)]
struct Transfers {
    first: u64,
    counts: Counts,
}

impl Transfers {
    fn merge(&mut self, other: Self) {
        self.first = self.first.min(other.first);
        self.counts.add(other.counts);
    }
}

#[derive(Default)]
struct Counters {
    by_pid: HashMap<u32, Transfers>,
    unresolved: HashMap<u32, Transfers>,
    incomplete: bool,
}

fn add(values: &mut HashMap<u32, Transfers>, id: u32, transfer: Transfers) -> bool {
    if let Some(known) = values.get_mut(&id) {
        known.merge(transfer);
        true
    } else if values.len() < 65_536 {
        values.insert(id, transfer);
        true
    } else {
        false
    }
}

#[derive(Default)]
struct Events {
    paging: page_io::PageIo,
    page_threads: HashMap<u32, Transfers>,
    // A Start or DCStart event relates a thread to its owning process. Older
    // events are resolved separately if the TID was later recycled.
    threads: HashMap<u32, (u32, u64)>,
    counters: Counters,
}

impl Events {
    fn page_transfer(&mut self, op: u8, object: usize, size: u32, issuer: Option<(u32, u64)>) {
        if !self.paging.transfer(op, object, size) {
            return;
        }
        if let Some((tid, first)) = issuer.filter(|&(t, _)| t != 0 && t != u32::MAX) {
            let counts = if op == 10 {
                Counts {
                    read: size.into(),
                    reads: 1,
                    ..Default::default()
                }
            } else {
                Counts {
                    write: size.into(),
                    writes: 1,
                    ..Default::default()
                }
            };
            // Unresolvable or excess issuers remain in the file totals only.
            add(&mut self.page_threads, tid, Transfers { first, counts });
        }
    }
    fn thread(&mut self, opcode: u8, tid: u32, pid: u32, time: u64) {
        match opcode {
            1 | 3 if tid != 0 && pid != 0 => {
                if self
                    .threads
                    .get(&tid)
                    .is_some_and(|(_, start)| *start > time)
                {
                    return;
                }
                if self.threads.len() < 65_536 || self.threads.contains_key(&tid) {
                    self.threads.insert(tid, (pid, time));
                }
            }
            2 | 4
                if self
                    .threads
                    .get(&tid)
                    .is_some_and(|(p, start)| *p == pid && *start <= time) =>
            {
                self.threads.remove(&tid);
            }
            _ => {}
        }
    }
    fn disk(&mut self, opcode: u8, tid: u32, time: u64, bytes: u32) {
        if !matches!(opcode, 10 | 11) || bytes == 0 {
            return;
        }
        if tid == 0 || tid == u32::MAX {
            self.counters.incomplete = true;
            return;
        }
        let transfer = Transfers {
            first: time,
            counts: if opcode == 10 {
                Counts {
                    read: bytes.into(),
                    reads: 1,
                    ..Default::default()
                }
            } else {
                Counts {
                    write: bytes.into(),
                    writes: 1,
                    ..Default::default()
                }
            },
        };
        let accepted =
            if let Some(&(pid, _)) = self.threads.get(&tid).filter(|(_, start)| *start <= time) {
                add(&mut self.counters.by_pid, pid, transfer)
            } else {
                add(&mut self.counters.unresolved, tid, transfer)
            };
        self.counters.incomplete |= !accepted;
    }
}

fn owner(tid: u32, earliest: u64) -> Option<u32> {
    let raw = unsafe { OpenThread(THREAD_QUERY_LIMITED_INFORMATION, 0, tid) };
    if raw.is_null() {
        return None;
    }
    let h = unsafe { OwnedHandle::from_raw_handle(raw) };
    let (mut creation, mut exit, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    if unsafe {
        GetThreadTimes(
            h.as_raw_handle(),
            &mut creation,
            &mut exit,
            &mut kernel,
            &mut user,
        )
    } == 0
        || crate::ticks(creation) > earliest
    {
        return None;
    }
    let pid = unsafe { GetProcessIdOfThread(h.as_raw_handle()) };
    (pid != 0).then_some(pid)
}

const RUNDOWN_RETRY_COOLDOWN: Duration = Duration::from_secs(5);
const RUNDOWN_IDLE_RECHECK: Duration = Duration::from_secs(15);

pub(super) struct DiskSampler {
    trace_name: Vec<u16>,
    last_loss: Option<(u32, u32)>,
    disk_loss: Option<(u32, u32)>,
    page_at: Option<Instant>,
    refresh_names: bool,
    last_rundown: Option<Instant>,
    trace: Option<KernelTrace>,
    consumer: Option<JoinHandle<()>>,
    live: Arc<AtomicBool>,
    events: Arc<Mutex<Events>>,
    since: Option<Instant>,
    elapsed: Option<Duration>,
    interval: HashMap<u32, Transfers>,
}

impl DiskSampler {
    pub(super) fn is_live(&self) -> bool {
        self.live.load(Ordering::Acquire) && self.consumer.as_ref().is_none_or(|t| !t.is_finished())
    }
    pub(super) fn start(paging: Option<&Paging>) -> Option<Self> {
        Self::start_trace(paging, false)
    }
    fn start_trace(paging: Option<&Paging>, page_only: bool) -> Option<Self> {
        let events = Arc::new(Mutex::new(Events::default()));
        if let Some(p) = paging {
            events.lock().ok()?.paging.watch(p);
        }
        let disk_events = events.clone();
        let disk = Provider::kernel(&DISK_IO_PROVIDER)
            .add_callback(move |r, s| {
                let op = r.opcode();
                if !matches!(op, 10 | 11) {
                    return;
                }
                if let Ok(schema) = s.event_schema(r) {
                    let p = Parser::create(r, &schema);
                    if let Ok(size) = p.try_parse::<u32>("TransferSize") {
                        let tid = p.try_parse::<u32>("IssuingThreadId");
                        let object = p.try_parse::<Pointer>("FileObject");
                        if let Ok(mut events) = disk_events.lock() {
                            if let Ok(object) = object {
                                events.page_transfer(
                                    op,
                                    *object,
                                    size,
                                    tid.as_ref()
                                        .ok()
                                        .copied()
                                        .zip(u64::try_from(r.raw_timestamp()).ok()),
                                );
                            } else {
                                events.paging.bad_event();
                            }
                            if page_only {
                                return;
                            }
                            if let (Ok(tid), Ok(stamp)) = (tid, u64::try_from(r.raw_timestamp())) {
                                events.disk(op, tid, stamp, size);
                            } else {
                                events.counters.incomplete = true;
                            }
                        }
                    } else if let Ok(mut state) = disk_events.lock() {
                        state.counters.incomplete = true;
                        state.paging.bad_event();
                    }
                } else if let Ok(mut state) = disk_events.lock() {
                    state.counters.incomplete = true;
                    state.paging.bad_event();
                }
            })
            .build();
        // DISK_FILE_IO enables name events, but their event-class GUID is FileIo, not DiskIo.
        let names = events.clone();
        let files = Provider::kernel(&KernelProvider::new(
            FILE_IO_PROVIDER.guid,
            DISK_FILE_IO_PROVIDER.flags,
        ))
        .add_callback(move |r, s| {
            let op = r.opcode();
            if !matches!(op, 0 | 32 | 35 | 36) {
                return;
            }
            let row = s.event_schema(r).ok().and_then(|schema| {
                let p = Parser::create(r, &schema);
                let object = *p.try_parse::<Pointer>("FileObject").ok()?;
                Some((
                    object,
                    if op == 35 {
                        String::new()
                    } else {
                        p.try_parse::<String>("FileName").ok()?
                    },
                ))
            });
            if let Ok(mut state) = names.lock() {
                if let Some((id, path)) = row {
                    state.paging.name(op, id, &path);
                } else {
                    state.paging.bad_event();
                }
            }
        })
        .build();
        let thread_events = events.clone();
        let threads = Provider::kernel(&THREAD_PROVIDER)
            .add_callback(move |r, s| {
                let op = r.opcode();
                if !(1..=4).contains(&op) {
                    return;
                }
                let event = s.event_schema(r).ok().and_then(|schema| {
                    let p = Parser::create(r, &schema);
                    Some((
                        p.try_parse::<u32>("ProcessId").ok()?,
                        p.try_parse::<u32>("TThreadId").ok()?,
                        u64::try_from(r.raw_timestamp()).ok()?,
                    ))
                });
                if let Ok(mut events) = thread_events.lock() {
                    if let Some((pid, tid, stamp)) = event {
                        events.thread(op, tid, pid, stamp);
                    } else {
                        events.counters.incomplete = true;
                    }
                }
            })
            .build();
        let stamp = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .ok()?
            .as_nanos();
        static SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let id = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let name = format!("TaskManager-Disk-{}-{stamp}-{id}", std::process::id());
        let props = TraceProperties {
            buffer_size: 256, // 256 KiB per buffer (2 MiB idle, up to 64 MiB burst for KernelRundown)
            min_buffer: 8,
            max_buffer: 256,
            flush_timer: Duration::from_secs(1),
            log_file_mode: LoggingMode::EVENT_TRACE_REAL_TIME_MODE
                | LoggingMode::EVENT_TRACE_NO_PER_PROCESSOR_BUFFERING,
        };
        let trace = KernelTrace::new()
            .named(name.clone())
            .set_trace_properties(props)
            .enable(disk)
            .enable(files);
        let trace = if page_only {
            trace
        } else {
            trace.enable(threads)
        };
        let (trace, handle) = match trace.start() {
            Ok(value) => value,
            Err(TraceError::EtwNativeError(EvntraceNativeError::AlreadyExist)) => return None,
            Err(_) => {
                // ferrisetw can fail during OpenTrace after it created this session.
                let _ = stop_trace_by_name(&name);
                return None;
            }
        };
        let live = Arc::new(AtomicBool::new(true));
        let status = live.clone();
        let consumer = thread::Builder::new()
            .name("disk-completions".into())
            .spawn(move || {
                let _ = KernelTrace::process_from_handle(handle);
                status.store(false, Ordering::Release);
            })
            .ok()?; // Dropping the trace releases its own session if thread creation failed.
        Some(Self {
            trace_name: name.encode_utf16().chain(Some(0)).collect(),
            last_loss: None,
            disk_loss: None,
            page_at: None,
            refresh_names: true,
            last_rundown: None,
            trace: Some(trace),
            consumer: Some(consumer),
            live,
            events,
            since: None,
            elapsed: None,
            interval: HashMap::new(),
        })
    }
    pub fn watch(&mut self, p: &Paging) {
        if let Ok(mut state) = self.events.lock() {
            if state.paging.watch(p) {
                self.refresh_names = true;
                state.page_threads.clear();
            }
        }
    }
    pub fn page_rates(&mut self, p: &mut Paging) {
        if !self.is_live() {
            return;
        }
        let now = Instant::now();
        let dt = self.page_at.replace(now).map(|v| now.duration_since(v));
        p.io_interval =
            dt.filter(|v| !v.is_zero() && *v <= crate::performance::paging::MAX_RATE_GAP);
        let stats = page_io::trace_stats(&self.trace_name);
        let loss = stats.map(|(_, v)| v);
        let continuous = loss.is_some() && (self.last_loss == loss || dt.is_none());
        self.last_loss = loss;
        let by_thread = if let Ok(mut state) = self.events.lock() {
            state.paging.finish(p, dt, continuous);
            std::mem::take(&mut state.page_threads)
        } else {
            return;
        };
        if p.io == crate::performance::paging::IoStatus::Live
            && let Some(dt) = dt
        {
            let by_pid = page_issuers(by_thread, owner);
            for process in &mut p.processes {
                if let Some(t) = by_pid.get(&process.key.pid)
                    && process
                        .key
                        .created_at
                        .is_some_and(|created| created <= t.first)
                {
                    let sec = dt.as_secs_f64();
                    process.page_io = Some(crate::performance::paging::FileRate {
                        read: t.counts.read as f64 / sec,
                        write: t.counts.write as f64 / sec,
                        read_ops: t.counts.reads as f64 / sec,
                        write_ops: t.counts.writes as f64 / sec,
                    });
                }
            }
        }
        self.refresh_names |= p.io == crate::performance::paging::IoStatus::Incomplete;
        let idle_recheck = matches!(
            p.io,
            crate::performance::paging::IoStatus::Waiting
                | crate::performance::paging::IoStatus::Partial
        ) && self
            .last_rundown
            .is_some_and(|last| now.duration_since(last) >= RUNDOWN_IDLE_RECHECK);
        if let Some((handle, _)) = stats
            && (self.refresh_names || idle_recheck)
            && self
                .last_rundown
                .is_none_or(|last| now.duration_since(last) >= RUNDOWN_RETRY_COOLDOWN)
            && p.files.as_ref().is_some_and(|f| !f.is_empty())
        {
            page_io::request_names(handle);
            self.last_rundown = Some(now);
            self.refresh_names = false;
        }
    }

    pub(super) fn poll(&mut self) -> bool {
        let loss = page_io::trace_stats(&self.trace_name).map(|(_, n)| n);
        self.finish_interval(loss, Instant::now())
    }
    fn finish_interval(&mut self, loss: Option<(u32, u32)>, now: Instant) -> bool {
        self.elapsed = None;
        let continuous = loss.is_some() && self.disk_loss == loss;
        self.disk_loss = loss;
        let start = self.since.replace(now);
        if !self.is_live() {
            return false;
        }
        let Ok(mut events) = self.events.lock() else {
            return false;
        };
        let mut current = std::mem::take(&mut events.counters);
        if !continuous || current.incomplete {
            // A missing thread exit/start can leave a recycled TID mapped to the old PID.
            events.threads.clear();
            return false;
        }
        drop(events);
        let Some(elapsed) = start.and_then(|s| now.checked_duration_since(s)) else {
            return false;
        };
        if elapsed.is_zero() || elapsed > crate::performance::paging::MAX_RATE_GAP {
            return false;
        }
        // Resolve only the TIDs without a matched lifecycle event once per interval.
        // No handle lookup or disk access is performed on each disk completion.
        for (tid, t) in current.unresolved {
            let Some(pid) = owner(tid, t.first) else {
                return false;
            };
            if !add(&mut current.by_pid, pid, t) {
                return false;
            }
        }
        self.interval = current.by_pid;
        self.elapsed = Some(elapsed);
        true
    }

    pub(super) fn counts(&self, key: ProcessKey) -> Option<Counts> {
        self.elapsed?;
        let created = key.created_at?;
        match self.interval.get(&key.pid) {
            Some(t) if created <= t.first => Some(t.counts),
            Some(_) => None, // The PID was reassigned during this interval.
            None => Some(Counts::default()),
        }
    }
    pub(super) fn measured(&self, key: ProcessKey) -> Option<(Counts, super::activity::Rates)> {
        let counts = self.counts(key)?;
        Some((counts, counts.rate(self.elapsed?)?))
    }
}

fn page_issuers(
    by_thread: HashMap<u32, Transfers>,
    resolve: impl Fn(u32, u64) -> Option<u32>,
) -> HashMap<u32, Transfers> {
    let mut by_pid = HashMap::new();
    for (tid, t) in by_thread {
        if let Some(pid) = resolve(tid, t.first) {
            add(&mut by_pid, pid, t);
        }
    }
    by_pid
}

impl Drop for DiskSampler {
    fn drop(&mut self) {
        drop(self.trace.take());
        if let Some(thread) = self.consumer.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paging_counts_only_bound_files_and_verified_initiators() {
        use crate::performance::paging::PageFile;
        let mut p = Paging {
            files: Some(vec![PageFile {
                path: r"C:\pagefile.sys".into(),
                nt_path: None,
                disks: None,
                policy: None,
                size: 65536,
                used: 8192,
                peak: 8192,
                rate: None,
            }]),
            ..Default::default()
        };
        let mut e = Events::default();
        e.paging.watch(&p);
        e.paging.name(32, 10, r"C:\pagefile.sys");
        e.paging.finish(&mut p, None, true);
        e.page_transfer(10, 10, 4096, Some((3, 100)));
        e.page_transfer(11, 10, 8192, None); // system total only
        e.page_transfer(10, 10, 4096, Some((4, 102))); // TID no longer verifiable
        e.page_transfer(11, 11, 9999, Some((3, 100))); // unrelated file
        e.paging.finish(&mut p, Some(Duration::from_secs(1)), true);
        let owners = page_issuers(e.page_threads, |tid, time| {
            (tid == 3 && time == 100).then_some(20)
        });
        assert_eq!(owners.len(), 1);
        assert_eq!(owners[&20].counts.bytes(), 4096);
        assert_eq!(p.rates().unwrap().read, 8192.);
        assert_eq!(p.rates().unwrap().write, 8192.);
    }
    #[test]
    fn accepts_only_completed_reads_and_writes_and_uses_the_issuing_thread() {
        let mut e = Events::default();
        e.thread(1, 20, 200, 10);
        e.disk(10, 20, 11, 4096);
        e.disk(11, 20, 12, 8192);
        e.disk(14, 20, 13, 2048);
        e.disk(10, u32::MAX, 13, 1024);
        assert_eq!(
            e.counters.by_pid[&200].counts,
            Counts {
                read: 4096,
                write: 8192,
                reads: 1,
                writes: 1
            }
        );
        e.thread(2, 20, 200, 15);
        e.thread(1, 20, 300, 20);
        e.disk(10, 20, 17, 10);
        e.disk(11, 20, 21, 20);
        assert_eq!(e.counters.by_pid[&300].counts.bytes(), 20);
        assert_eq!(e.counters.unresolved[&20].counts.bytes(), 10);
    }
    #[test]
    fn elapsed_rate_rejects_recycled_pids_and_reports_idle_processes() {
        let mut s = DiskSampler {
            trace_name: vec![],
            last_loss: None,
            disk_loss: None,
            page_at: None,
            refresh_names: false,
            last_rundown: None,
            trace: None,
            consumer: None,
            live: Arc::new(AtomicBool::new(true)),
            events: Default::default(),
            since: None,
            elapsed: Some(Duration::from_secs(2)),
            interval: HashMap::from([(
                2,
                Transfers {
                    first: 30,
                    counts: Counts {
                        read: 1000,
                        reads: 1,
                        ..Default::default()
                    },
                },
            )]),
        };
        let key = |pid, start| ProcessKey {
            pid,
            created_at: Some(start),
        };
        assert_eq!(s.measured(key(2, 28)).map(|(_, r)| r.bytes()), Some(500.));
        assert_eq!(s.counts(key(2, 29)).map(Counts::bytes), Some(1000));
        assert_eq!(s.counts(key(2, 32)), None);
        assert_eq!(s.measured(key(3, 28)).map(|(_, r)| r.bytes()), Some(0.));
        s.elapsed = None;
        assert!(s.measured(key(2, 28)).is_none());

        let now = Instant::now();
        let tick = Duration::from_secs(1);
        assert!(!s.finish_interval(Some((0, 0)), now));
        s.events.lock().unwrap().thread(1, 20, 200, 10);
        s.events.lock().unwrap().disk(10, 20, 11, 4096);
        assert!(s.finish_interval(Some((0, 0)), now + tick));
        assert_eq!(s.counts(key(200, 1)).unwrap().read, 4096);
        assert!(!s.finish_interval(Some((1, 0)), now + 2 * tick));
        assert!(s.counts(key(200, 1)).is_none());
        assert!(s.events.lock().unwrap().threads.is_empty());
        s.events.lock().unwrap().disk(11, u32::MAX, 21, 4096);
        assert!(!s.finish_interval(Some((1, 0)), now + 3 * tick));
        assert!(s.counts(key(200, 1)).is_none());
        assert!(s.finish_interval(Some((1, 0)), now + 4 * tick));
        assert_eq!(s.counts(key(200, 1)), Some(Counts::default()));
    }
}
