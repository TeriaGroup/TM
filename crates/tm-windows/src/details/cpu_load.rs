//! A short, read-only measurement for the process resource inspector.
mod scheduler;
mod service;
#[cfg(test)]
mod tests;
mod trace;

use super::system::Reader;
use std::{
    collections::{HashMap, HashSet},
    thread,
    time::{Duration, Instant},
};
use tm_core::ProcessKey;
use windows_sys::Win32::{
    Foundation::FILETIME,
    System::{
        SystemInformation::GetSystemTimePreciseAsFileTime,
        WindowsProgramming::SYSTEM_THREAD_INFORMATION,
    },
};

pub struct ThreadLoad {
    pub pid: u32,
    pub tid: u32,
    pub percent: Option<f64>,
}
pub struct Measurement {
    pub seconds: f64,
    pub processors: Result<Vec<Option<f64>>, String>,
    pub threads: Vec<ThreadLoad>,
}

#[derive(Hash, Eq, PartialEq, Clone, Copy)]
struct ThreadId {
    pid: u32,
    tid: u32,
    born: u64,
}
type Times = HashMap<ThreadId, Option<u64>>;

pub(super) fn clock() -> u64 {
    let mut now = FILETIME::default();
    unsafe { GetSystemTimePreciseAsFileTime(&mut now) };
    crate::ticks(now)
}
struct Baseline {
    times: Times,
    processes: HashMap<u32, u64>,
}
fn snapshot(
    reader: &mut Reader,
    targets: Option<&HashSet<ProcessKey>>,
) -> Result<Baseline, String> {
    let mut times = Times::new();
    let mut processes = HashMap::new();
    reader
        .read_with_threads(|key, bytes| {
            let Some(created) = key.created_at else {
                return;
            };
            if key.pid == 0 || targets.is_some_and(|t| !t.contains(&key)) {
                return;
            }
            let mut valid = true;
            for row in bytes.chunks_exact(size_of::<SYSTEM_THREAD_INFORMATION>()) {
                // The SDK reserves the three LARGE_INTEGERs for kernel, user and creation time.
                let t = unsafe {
                    row.as_ptr()
                        .cast::<SYSTEM_THREAD_INFORMATION>()
                        .read_unaligned()
                };
                let [kernel, user, born] = t.Reserved1;
                let tid = t.ClientId.UniqueThread as usize;
                if t.ClientId.UniqueProcess as usize != key.pid as usize
                    || tid == 0
                    || tid > u32::MAX as usize
                    || born <= 0
                {
                    valid = false;
                    break;
                }
                let ticks = u64::try_from(kernel)
                    .ok()
                    .zip(u64::try_from(user).ok())
                    .and_then(|(k, u)| k.checked_add(u));
                times.insert(
                    ThreadId {
                        pid: key.pid,
                        tid: tid as u32,
                        born: born as u64,
                    },
                    ticks,
                );
            }
            if valid {
                processes.insert(key.pid, created);
            }
        })
        .ok_or("Windows не вернула снимок потоков.")?;
    if targets.is_some_and(|t| t.len() != processes.len()) {
        return Err(
            "Состав выборки изменился или Windows не вернула сведения о потоках. Повторите замер."
                .into(),
        );
    }
    Ok(Baseline { times, processes })
}
fn thread_loads(before: &Times, after: Times, start: u64, elapsed: Duration) -> Vec<ThreadLoad> {
    let mut rows: Vec<_> = after
        .into_iter()
        .map(|(id, current)| {
            let baseline = before
                .get(&id)
                .copied()
                .unwrap_or_else(|| (id.born >= start).then_some(0));
            let percent = current
                .zip(baseline)
                .and_then(|(c, b)| c.checked_sub(b))
                .map(|delta| (delta as f64 / 100_000. / elapsed.as_secs_f64()).min(100.));
            ThreadLoad {
                pid: id.pid,
                tid: id.tid,
                percent,
            }
        })
        .collect();
    rows.sort_unstable_by(|a, b| {
        b.percent
            .partial_cmp(&a.percent)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.pid.cmp(&b.pid))
            .then(a.tid.cmp(&b.tid))
    });
    rows
}
/// Capture one interval, off the UI thread. A denied kernel trace does not prevent
/// ordinary per-thread CPU time from being measured.
pub fn measure(keys: &[ProcessKey]) -> Result<Measurement, String> {
    measure_from(keys, service::ENDPOINT)
}
pub(crate) fn measure_from(keys: &[ProcessKey], endpoint: &str) -> Result<Measurement, String> {
    let targets: HashSet<_> = keys.iter().copied().collect();
    if targets.is_empty() || targets.iter().any(|k| k.pid == 0 || k.created_at.is_none()) {
        return Err("Для замера нужен действующий экземпляр приложения.".into());
    }
    let requested = clock();
    let publisher = crate::publication::request(endpoint).is_ok();
    let trace = (!publisher).then(trace::Session::start);
    let mut reader = Reader::default();
    let before = snapshot(&mut reader, Some(&targets))?;
    let start = clock();
    let timer = Instant::now();
    thread::sleep(Duration::from_secs(1));
    let end = clock();
    let after = snapshot(&mut reader, Some(&targets))?;
    let elapsed = timer.elapsed();
    let processors = match trace {
        Some(session) => session.and_then(|s| {
            let interval = interval(start, end, elapsed)?;
            let charges = scheduler::charges(
                s.finish()?,
                &before.times,
                &before.processes,
                start,
                end,
                crate::logical_cpus() as usize,
            )?;
            Ok(scheduler::percentages(&charges, &targets, interval))
        }),
        None => service::receive(endpoint, requested, &targets),
    };
    Ok(Measurement {
        seconds: elapsed.as_secs_f64(),
        processors,
        threads: thread_loads(&before.times, after.times, start, elapsed),
    })
}
fn interval(start: u64, end: u64, elapsed: Duration) -> Result<u64, String> {
    end.checked_sub(start)
        .filter(|&d| d > 0 && d.abs_diff((elapsed.as_nanos() / 100) as u64) < 2_000_000)
        .ok_or_else(|| "Во время замера изменились системные часы. Повторите замер.".into())
}
