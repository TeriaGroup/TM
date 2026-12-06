use ferrisetw::{
    native::EvntraceNativeError,
    parser::Parser,
    provider::Provider,
    trace::{TraceError, TraceTrait, UserTrace},
};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    thread::{self, JoinHandle},
};

/// The kernel provider reports TCP and UDP transfers for IPv4 and IPv6.
/// Only the owning PID and the byte count are retained, for one sampling interval.
pub(super) struct Network {
    trace: Option<UserTrace>,
    consumer: Option<JoinHandle<()>>,
    bytes: Arc<Mutex<HashMap<u32, u64>>>,
}
impl Network {
    pub fn start() -> Option<Self> {
        let bytes = Arc::new(Mutex::new(HashMap::<u32, u64>::new()));
        let totals = Arc::clone(&bytes);
        let provider = Provider::by_guid("7dd42a49-5329-4832-8dfd-43d979153a88")
            .add_callback(move |record, locator| {
                if !matches!(record.event_id(), 10 | 11 | 26 | 27 | 42 | 43 | 58 | 59) {
                    return;
                }
                if let Ok(schema) = locator.event_schema(record) {
                    let parser = Parser::create(record, &schema);
                    if let (Ok(pid), Ok(size)) = (
                        parser.try_parse::<u32>("PID"),
                        parser.try_parse::<u32>("size"),
                    ) {
                        *totals.lock().unwrap().entry(pid).or_default() += u64::from(size);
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
        })
    }
    pub fn is_live(&self) -> bool {
        self.consumer.as_ref().is_some_and(|t| !t.is_finished())
    }
    pub fn take(&self) -> Option<HashMap<u32, u64>> {
        if !self.is_live() {
            return None;
        }
        let interval = std::mem::take(&mut *self.bytes.lock().ok()?);
        self.is_live().then_some(interval)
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
    fn a_quiet_consumer_is_distinct_from_a_stopped_consumer() {
        let (stop, wait) = std::sync::mpsc::channel::<()>();
        let network = Network {
            trace: None,
            consumer: Some(thread::spawn(move || {
                let _ = wait.recv();
            })),
            bytes: Default::default(),
        };
        assert!(network.take().unwrap().is_empty());
        network.bytes.lock().unwrap().insert(123, 4096);
        assert_eq!(network.take().unwrap().get(&123), Some(&4096));
        drop(stop);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while network.is_live() {
            assert!(std::time::Instant::now() < deadline);
            thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(network.take().is_none());
    }
}
