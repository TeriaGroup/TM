//! The desktop requests a fixed read-only publication. Only known paging files
//! and validated issuing process instances leave the service.
use super::DiskSampler;
use crate::performance::paging::{FileRate, IoStatus, Paging, ProcessMemory, Reader};
use serde::{Deserialize, Serialize};
use std::{
    cell::RefCell,
    collections::HashMap,
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

const ENDPOINT: &str = r"Global\Dufa.TM.Paging.v1";
const CAP: usize = 256 * 1024;
#[derive(Serialize, Deserialize)]
struct Frame {
    at: u64,
    #[serde(default)]
    interval: Option<Duration>,
    io: IoStatus,
    files: Vec<(String, Option<FileRate>)>,
    issuers: Vec<(u32, u64, FileRate)>,
}
struct Service {
    files: Reader,
    processes: super::super::system::Reader,
    trace: Option<DiskSampler>,
    retry: Instant,
}
impl Service {
    fn new() -> Self {
        Self {
            files: Reader::new(),
            processes: Default::default(),
            trace: None,
            retry: Instant::now(),
        }
    }
    fn read(&mut self) -> Frame {
        let mut p = self.files.sample(None);
        if p.files.as_ref().is_none_or(Vec::is_empty) {
            self.trace.take();
        } else if self
            .trace
            .as_ref()
            .is_none_or(|s| !s.live.load(Ordering::Acquire))
            && Instant::now() >= self.retry
        {
            self.trace = DiskSampler::start_trace(Some(&p), true);
            self.retry = Instant::now() + Duration::from_secs(30);
        }
        if let Some(trace) = &mut self.trace {
            trace.watch(&p);
            p.processes = self
                .processes
                .read()
                .unwrap_or_default()
                .into_iter()
                .filter_map(|r| {
                    let key = tm_core::ProcessKey {
                        pid: r.pid,
                        created_at: Some(r.stats?.created?),
                    };
                    Some(ProcessMemory {
                        key,
                        name: String::new(),
                        commit: None,
                        private_ws: None,
                        page_io: None,
                    })
                })
                .collect();
            trace.page_rates(&mut p);
        }
        Frame {
            at: crate::performance::hotspot::millis(),
            interval: p.io_interval,
            io: p.io,
            files: p
                .files
                .unwrap_or_default()
                .into_iter()
                .map(|f| (f.path, f.rate))
                .collect(),
            issuers: p
                .processes
                .iter()
                .filter_map(|r| Some((r.key.pid, r.key.created_at?, r.page_io?)))
                .collect(),
        }
    }
}
// Both calls originate on the same dedicated service thread. Reset on idle
// also drops the ETW session and joins its consumer.
thread_local! {static SERVICE: RefCell<Option<Service>> = const { RefCell::new(None) };}
#[unsafe(no_mangle)]
extern "system" fn TmStopPaging() {
    SERVICE.with_borrow_mut(|s| {
        s.take();
    });
}
#[unsafe(no_mangle)]
unsafe extern "system" fn TmCapturePaging(output: *mut u8, capacity: usize) -> usize {
    if output.is_null() || capacity != CAP - 8 {
        return 0;
    }
    let Ok(mut frame) = std::panic::catch_unwind(|| {
        SERVICE.with_borrow_mut(|s| s.get_or_insert_with(Service::new).read())
    }) else {
        return 0;
    };
    let Ok(mut bytes) = serde_json::to_vec(&frame) else {
        return 0;
    };
    if bytes.len() > capacity {
        frame.issuers.clear();
        let Ok(compact) = serde_json::to_vec(&frame) else {
            return 0;
        };
        if compact.len() > capacity {
            return 0;
        }
        bytes = compact;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), output, bytes.len());
    }
    bytes.len()
}
pub(in crate::details) fn sample(p: &mut Paging) {
    if p.files.as_ref().is_none_or(Vec::is_empty) || crate::publication::request(ENDPOINT).is_err()
    {
        return;
    }
    p.io = IoStatus::Waiting;
    p.service_io = true;
    if let Some((_, bytes)) = crate::publication::snapshot(ENDPOINT, CAP)
        && let Ok(frame) = serde_json::from_slice(&bytes)
    {
        apply(p, frame, crate::performance::hotspot::millis());
    }
}
fn valid(r: FileRate) -> bool {
    [r.read, r.write, r.read_ops, r.write_ops]
        .into_iter()
        .all(|v| v.is_finite() && v >= 0.)
}
fn apply(p: &mut Paging, f: Frame, now: u64) {
    if now.checked_sub(f.at).is_none_or(|age| age > 5000) {
        return;
    }
    let Some(files) = p.files.as_mut() else {
        return;
    };
    if f.files.len() != files.len() {
        return;
    }
    let measured: HashMap<_, _> = f.files.into_iter().collect();
    if measured.len() != files.len()
        || !files.iter().all(|file| {
            measured
                .get(&file.path)
                .is_some_and(|rate| rate.is_none_or(valid))
        })
    {
        return;
    }
    let known = measured.values().filter(|r| r.is_some()).count();
    let consistent = match f.io {
        IoStatus::Live => known == files.len(),
        IoStatus::Partial => known > 0 && known < files.len(),
        _ => known == 0,
    };
    if !consistent {
        return;
    }
    for file in files {
        file.rate = measured[&file.path];
    }
    p.io = f.io;
    p.publication_ms = Some(f.at);
    p.io_interval = f
        .interval
        .filter(|v| !v.is_zero() && *v <= crate::performance::paging::MAX_RATE_GAP);
    if f.io != IoStatus::Live {
        return;
    }
    let issuers: HashMap<_, _> = f
        .issuers
        .into_iter()
        .filter(|(_, _, r)| valid(*r))
        .map(|(pid, born, rate)| ((pid, Some(born)), rate))
        .collect();
    for process in &mut p.processes {
        process.page_io = issuers
            .get(&(process.key.pid, process.key.created_at))
            .copied();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::performance::paging::PageFile;
    #[test]
    fn service_publication_requires_current_file_set_interval_and_process_instance() {
        let path = r"C:\pagefile.sys";
        let reading = FileRate {
            read: 4096.,
            read_ops: 1.,
            ..Default::default()
        };
        let frame = || Frame {
            at: 20_000,
            interval: Some(Duration::from_secs(2)),
            io: IoStatus::Live,
            files: vec![(path.into(), Some(reading))],
            issuers: vec![(42, 500, reading)],
        };
        let desktop = |created_at| Paging {
            files: Some(vec![PageFile {
                path: path.into(),
                nt_path: None,
                disks: None,
                policy: None,
                size: 1 << 20,
                used: 4096,
                peak: 8192,
                rate: None,
            }]),
            processes: vec![ProcessMemory {
                name: "app".into(),
                key: tm_core::ProcessKey {
                    pid: 42,
                    created_at,
                },
                commit: None,
                private_ws: None,
                page_io: None,
            }],
            ..Default::default()
        };
        let mut p = desktop(Some(500));
        apply(&mut p, frame(), 26_000);
        assert!(p.rates().is_none());
        let mut other = frame();
        other.files[0].0 = r"D:\pagefile.sys".into();
        apply(&mut p, other, 20_200);
        assert!(p.rates().is_none());
        apply(&mut p, frame(), 20_200);
        assert_eq!(p.io_interval, Some(Duration::from_secs(2)));
        assert_eq!(p.publication_ms, Some(20_000));
        assert!(p.unattributed(p.rates().unwrap()).is_none());
        assert_eq!(p.processes[0].page_io, Some(reading));
        let mut reused = desktop(Some(501));
        apply(&mut reused, frame(), 20_200);
        assert_eq!(reused.rates(), Some(reading));
        assert_eq!(reused.unattributed(reused.rates().unwrap()), Some(reading));
        assert!(reused.processes[0].page_io.is_none());
        let mut old = serde_json::to_value(frame()).unwrap();
        old.as_object_mut().unwrap().remove("interval");
        apply(&mut p, serde_json::from_value(old).unwrap(), 20_201);
        assert!(p.io_interval.is_none());
        assert_eq!(p.rates(), Some(reading));
    }
}
