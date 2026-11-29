//! The service accepts one fixed refresh event. Only per-process CPU ticks
//! leave its address space, never scheduler records, thread handles or commands.
use super::*;
use crate::publication;
use serde::{Deserialize, Serialize};

pub(super) const ENDPOINT: &str = r"Global\Dufa.TM.Cpu.v1";
const CAPACITY: usize = 1024 * 1024;

#[derive(Serialize, Deserialize)]
struct Frame {
    stamp: u64,
    sample: Result<Totals, String>,
}
#[derive(Serialize, Deserialize)]
struct Totals {
    start: u64,
    end: u64,
    processes: HashMap<u32, u64>,
    cpus: scheduler::Charges,
}
fn capture() -> Result<Totals, String> {
    let trace = trace::Session::start()?;
    let mut reader = Reader::default();
    let mut before = snapshot(&mut reader, None)?;
    let start = clock();
    let timer = Instant::now();
    thread::sleep(Duration::from_secs(1));
    let end = clock();
    interval(start, end, timer.elapsed())?;
    let after = reader
        .read()
        .ok_or("Служба не получила список процессов.")?;
    let events = trace.finish()?;
    // A PID is reportable only if it denoted the same process at both ends.
    let stable = after
        .into_iter()
        .filter_map(|row| {
            let created = row.stats?.created?;
            (before.processes.get(&row.pid) == Some(&created)).then_some((row.pid, created))
        })
        .collect();
    before
        .times
        .retain(|id, _| before.processes.contains_key(&id.pid));
    let cpus = scheduler::charges(
        events,
        &before.times,
        &before.processes,
        start,
        end,
        crate::logical_cpus() as usize,
    )?;
    Ok(Totals {
        start,
        end,
        processes: stable,
        cpus,
    })
}

// Called only by the installed TMHardwareSensors service with its own output
// buffer. No arguments from a desktop client cross this native boundary.
#[unsafe(no_mangle)]
unsafe extern "system" fn TmCaptureCpu(output: *mut u8, capacity: usize) -> usize {
    if output.is_null() || capacity != CAPACITY - 8 {
        return 0;
    }
    let sample =
        std::panic::catch_unwind(capture).unwrap_or_else(|_| Err("Сбор данных ЦП прерван.".into()));
    let mut frame = Frame {
        stamp: clock(),
        sample,
    };
    let Ok(mut bytes) = serde_json::to_vec(&frame) else {
        return 0;
    };
    if bytes.len() > capacity {
        frame.sample = Err("Снимок ЦП превышает размер буфера службы.".into());
        let Ok(message) = serde_json::to_vec(&frame) else {
            return 0;
        };
        bytes = message;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), output, bytes.len());
    }
    bytes.len()
}

fn decode(
    bytes: &[u8],
    requested: u64,
    now: u64,
    targets: &HashSet<ProcessKey>,
    cpu_count: usize,
) -> Option<Result<Vec<Option<f64>>, String>> {
    let frame: Frame = serde_json::from_slice(bytes).ok()?;
    if frame.stamp < requested || now.checked_sub(frame.stamp)? > 50_000_000 {
        return None;
    }
    let sample = match frame.sample {
        Ok(s) => s,
        Err(e) => return Some(Err(e)),
    };
    let duration = sample.end.checked_sub(sample.start)?;
    if sample.end < requested
        || sample.end > frame.stamp
        || duration == 0
        || duration > 50_000_000
        || sample.cpus.len() != cpu_count
    {
        return None;
    }
    if targets
        .iter()
        .any(|k| sample.processes.get(&k.pid).copied() != k.created_at)
    {
        return Some(Err(
            "Процесс не входил в полный интервал замера службы. Ожидаем следующий замер.".into(),
        ));
    }
    Some(Ok(scheduler::percentages(&sample.cpus, targets, duration)))
}
pub(super) fn receive(
    name: &str,
    requested: u64,
    targets: &HashSet<ProcessKey>,
) -> Result<Vec<Option<f64>>, String> {
    let deadline = Instant::now() + Duration::from_secs(3);
    let cpu_count = crate::logical_cpus() as usize;
    let mut seen = None;
    loop {
        if let Some((seq, bytes)) = publication::snapshot(name, CAPACITY)
            && seen != Some(seq)
        {
            if let Some(result) = decode(&bytes, requested, clock(), targets, cpu_count) {
                return result;
            }
            seen = Some(seq);
            let _ = publication::request(name);
        }
        if Instant::now() >= deadline {
            return Err("Служба мониторинга TM не вернула свежий замер ЦП.".into());
        }
        thread::sleep(Duration::from_millis(80));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clients_select_only_their_exact_instances_from_a_fresh_complete_interval() {
        let frame = Frame {
            stamp: 301,
            sample: Ok(Totals {
                start: 200,
                end: 300,
                processes: HashMap::from([(1, 50), (2, 52), (3, 68)]),
                cpus: vec![
                    Some(HashMap::from([(1, 40), (3, 20)])),
                    Some(HashMap::new()),
                    None,
                ],
            }),
        };
        let bytes = serde_json::to_vec(&frame).unwrap();
        let mut group = HashSet::from([
            ProcessKey {
                pid: 1,
                created_at: Some(50),
            },
            ProcessKey {
                pid: 2,
                created_at: Some(52),
            },
        ]);
        assert_eq!(
            decode(&bytes, 205, 305, &group, 3).unwrap().unwrap(),
            [Some(40.), Some(0.), None]
        );
        assert!(decode(&bytes, 305, 310, &group, 3).is_none());
        assert!(decode(&bytes, 199, 299, &group, 3).is_none());
        group.insert(ProcessKey {
            pid: 3,
            created_at: Some(70),
        });
        assert!(decode(&bytes, 199, 320, &group, 3).unwrap().is_err());
        assert!(decode(&bytes, 199, 320, &group, 2).is_none());
    }
}
