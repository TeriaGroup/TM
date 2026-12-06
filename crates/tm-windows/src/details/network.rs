use ferrisetw::{
    native::EvntraceNativeError,
    parser::Parser,
    provider::Provider,
    trace::{TraceError, TraceTrait, UserTrace},
};
use serde::{Deserialize, Serialize};
use std::{
    cell::RefCell,
    collections::HashMap,
    sync::{Arc, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use tm_core::ProcessKey;

pub(super) const ENDPOINT: &str = r"Global\Dufa.TM.Network.v1";
const CAPACITY: usize = 256 * 1024;
const MAX_AGE_TICKS: u64 = 50_000_000;

#[derive(Clone, Copy, Serialize, Deserialize)]
struct Transfer {
    bytes: u64,
    first: u64,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Interval {
    start: u64,
    end: u64,
    transfers: HashMap<u32, Transfer>,
}
impl Interval {
    pub fn rate(&self, key: ProcessKey) -> Option<f64> {
        let born = key
            .created_at
            .filter(|&t| key.pid != 0 && t <= self.start)?;
        let bytes = match self.transfers.get(&key.pid) {
            Some(t) if born <= t.first && t.first <= self.end => t.bytes,
            Some(_) => return None,
            None => 0,
        };
        Some(bytes as f64 * 10_000_000. / (self.end - self.start) as f64)
    }

    fn decode(bytes: &[u8], now: u64) -> Option<Self> {
        let frame: Option<Self> = serde_json::from_slice(bytes).ok()?;
        let frame = frame?;
        (frame.start != 0
            && now.checked_sub(frame.end)? <= MAX_AGE_TICKS
            && (1..=MAX_AGE_TICKS).contains(&frame.end.checked_sub(frame.start)?))
        .then_some(frame)
    }
}

#[derive(Default)]
pub(super) struct Reader {
    trace: Option<Network>,
    retry: Option<Instant>,
}
impl Reader {
    pub fn sample(&mut self, endpoint: &str) -> Option<Interval> {
        if crate::publication::request(endpoint).is_ok() {
            self.trace = None;
            return Interval::decode(
                &crate::publication::snapshot(endpoint, CAPACITY)?.1,
                super::cpu_load::clock(),
            );
        }
        self.capture()
    }

    fn capture(&mut self) -> Option<Interval> {
        super::refresh_trace(
            &mut self.trace,
            &mut self.retry,
            Instant::now(),
            Network::is_live,
            Network::start,
        );
        self.trace.as_mut()?.sample()
    }
}

// Only the installed publisher calls these functions with its own buffer.
thread_local! { static SERVICE: RefCell<Reader> = RefCell::new(Reader::default()); }

#[unsafe(no_mangle)]
extern "system" fn TmStopNetwork() {
    SERVICE.with_borrow_mut(|reader| *reader = Reader::default());
}

#[unsafe(no_mangle)]
unsafe extern "system" fn TmCaptureNetwork(output: *mut u8, capacity: usize) -> usize {
    if output.is_null() || capacity != CAPACITY - 8 {
        return 0;
    }
    let sample =
        std::panic::catch_unwind(|| SERVICE.with_borrow_mut(Reader::capture)).unwrap_or(None);
    let Ok(data) = serde_json::to_vec(&sample) else {
        return 0;
    };
    // Missing or oversized snapshots must invalidate the previous interval.
    let data = if data.len() > capacity {
        b"null"
    } else {
        &data[..]
    };
    unsafe { std::ptr::copy_nonoverlapping(data.as_ptr(), output, data.len()) };
    data.len()
}

/// The kernel provider reports TCP and UDP transfers for IPv4 and IPv6.
/// Only the owning PID and the byte count are retained, for one sampling interval.
struct Network {
    trace: Option<UserTrace>,
    consumer: Option<JoinHandle<()>>,
    bytes: Arc<Mutex<HashMap<u32, Transfer>>>,
    since: Option<(Instant, u64)>,
}
impl Network {
    pub fn start() -> Option<Self> {
        let bytes = Arc::new(Mutex::new(HashMap::<u32, Transfer>::new()));
        let totals = Arc::clone(&bytes);
        let provider = Provider::by_guid("7dd42a49-5329-4832-8dfd-43d979153a88")
            .add_callback(move |record, locator| {
                if !matches!(record.event_id(), 10 | 11 | 26 | 27 | 42 | 43 | 58 | 59) {
                    return;
                }
                if let Ok(schema) = locator.event_schema(record) {
                    let parser = Parser::create(record, &schema);
                    if let (Ok(pid), Ok(size), Ok(stamp)) = (
                        parser.try_parse::<u32>("PID"),
                        parser.try_parse::<u32>("size"),
                        u64::try_from(record.raw_timestamp()),
                    ) && pid != 0
                        && stamp != 0
                        && let Ok(mut totals) = totals.lock()
                    {
                        let t = totals.entry(pid).or_insert(Transfer {
                            bytes: 0,
                            first: stamp,
                        });
                        t.first = t.first.min(stamp);
                        t.bytes = t.bytes.saturating_add(u64::from(size));
                    }
                }
            })
            .build();
        // A provider can fail after the ETW session was created. Clean up only our named session.
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_nanos();
        let name = format!("TaskManager-Network-{}-{nonce}", std::process::id());
        let (trace, handle) = match UserTrace::new()
            .named(name.clone())
            .enable(provider)
            .start()
        {
            Ok(pair) => pair,
            Err(TraceError::EtwNativeError(EvntraceNativeError::AlreadyExist)) => return None,
            Err(_) => {
                let _ = ferrisetw::trace::stop_trace_by_name(&name);
                return None;
            }
        };
        let consumer = thread::Builder::new()
            .name("network-completions".into())
            .spawn(move || {
                let _ = UserTrace::process_from_handle(handle);
            })
            .ok()?;
        Some(Self {
            trace: Some(trace),
            consumer: Some(consumer),
            bytes,
            since: None,
        })
    }
    pub fn is_live(&self) -> bool {
        self.consumer.as_ref().is_some_and(|t| !t.is_finished())
    }
    fn take(&self) -> Option<HashMap<u32, Transfer>> {
        if !self.is_live() {
            return None;
        }
        let interval = std::mem::take(&mut *self.bytes.lock().ok()?);
        self.is_live().then_some(interval)
    }
    fn sample(&mut self) -> Option<Interval> {
        let at = Instant::now();
        let end = super::cpu_load::clock();
        let start = self.since.replace((at, end));
        let transfers = self.take()?;
        let (before, start) = start?;
        let elapsed = at.duration_since(before);
        let ticks = end.checked_sub(start)?;
        if !(1..=MAX_AGE_TICKS).contains(&ticks)
            || ticks.abs_diff((elapsed.as_nanos() / 100) as u64) > 2_000_000
            || elapsed > Duration::from_secs(5)
        {
            return None;
        }
        Some(Interval {
            start,
            end,
            transfers,
        })
    }
}
impl Drop for Network {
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
    fn rates_require_a_fresh_interval_and_the_same_process_instance() {
        let frame = Interval {
            start: 10_000_000,
            end: 20_000_000,
            transfers: HashMap::from([
                (
                    7,
                    Transfer {
                        bytes: 4096,
                        first: 12_000_000,
                    },
                ),
                (
                    8,
                    Transfer {
                        bytes: 256,
                        first: 2_000_000,
                    },
                ),
            ]),
        };
        let encoded = serde_json::to_vec(&frame).unwrap();
        let interval = Interval::decode(&encoded, 21_000_000).unwrap();
        let rate = |pid, created_at| interval.rate(ProcessKey { pid, created_at });
        assert_eq!(rate(7, Some(5_000_000)), Some(4096.));
        assert_eq!(rate(8, Some(5_000_000)), None); // buffered activity predates this PID instance
        assert_eq!(rate(9, Some(5_000_000)), Some(0.));
        assert_eq!(rate(9, Some(15_000_000)), None);
        assert_eq!(rate(9, None), None);
        assert!(Interval::decode(&encoded, frame.end + MAX_AGE_TICKS + 1).is_none());
        assert!(Interval::decode(&encoded, frame.end - 1).is_none());
        assert!(Interval::decode(b"null", frame.end).is_none());
    }

    #[test]
    fn a_quiet_consumer_is_distinct_from_a_stopped_consumer() {
        let (stop, wait) = std::sync::mpsc::channel::<()>();
        let network = Network {
            trace: None,
            consumer: Some(thread::spawn(move || {
                let _ = wait.recv();
            })),
            bytes: Default::default(),
            since: None,
        };
        assert!(network.take().unwrap().is_empty());
        network.bytes.lock().unwrap().insert(
            123,
            Transfer {
                bytes: 4096,
                first: 10,
            },
        );
        assert_eq!(network.take().unwrap().get(&123).unwrap().bytes, 4096);
        drop(stop);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while network.is_live() {
            assert!(std::time::Instant::now() < deadline);
            thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(network.take().is_none());
    }
}
