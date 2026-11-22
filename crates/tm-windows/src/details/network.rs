use ferrisetw::{parser::Parser, provider::Provider, trace::UserTrace};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

/// The kernel provider reports TCP and UDP transfers for IPv4 and IPv6.
/// Only the owning PID and the byte count are retained, for one sampling interval.
pub(super) struct Network {
    _trace: UserTrace,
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
        let trace = match UserTrace::new()
            .named(name.clone())
            .enable(provider)
            .start_and_process()
        {
            Ok(trace) => trace,
            Err(_) => {
                let _ = ferrisetw::trace::stop_trace_by_name(&name);
                return None;
            }
        };
        Some(Self {
            _trace: trace,
            bytes,
        })
    }
    pub fn take(&self) -> HashMap<u32, u64> {
        std::mem::take(&mut *self.bytes.lock().unwrap())
    }
}
