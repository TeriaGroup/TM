use eframe::egui;
use std::{
    io,
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use tm_windows::{
    details::{Collector, Record},
    performance::{Monitor, Snapshot, hotspot::Report},
};

pub struct Sample {
    pub processes: io::Result<Vec<Record>>,
    pub hardware: Snapshot,
    pub clock: windows_sys::Win32::Foundation::SYSTEMTIME,
}
enum Command {
    Archive(Instant),
    Refresh,
    Interval(Option<Duration>),
    Hwinfo(bool),
    Hotspot(Sender<Report>),
    Hardware(Sender<Snapshot>),
    Stop,
}
#[derive(Clone)]
pub(crate) struct EpisodeWake(Sender<Command>);
impl EpisodeWake {
    pub(crate) fn arm(&self, mark: Instant) {
        let _ = self.0.send(Command::Archive(mark));
    }
}
pub struct Worker {
    mailbox: Arc<Mutex<Option<Sample>>>,
    commands: Sender<Command>,
    thread: Option<JoinHandle<()>>,
    pub recorder: crate::performance::diagnosis::Shared,
}
impl Worker {
    pub fn new(
        ctx: egui::Context,
        interval: Option<Duration>,
        hwinfo: bool,
        history: impl FnMut(&[Record]) + Send + 'static,
    ) -> io::Result<Self> {
        let (tx, rx) = mpsc::channel();
        let mailbox = Arc::new(Mutex::new(None));
        let out = mailbox.clone();
        let recorder = crate::performance::diagnosis::Shared::default();
        {
            let mut data = recorder.lock().unwrap();
            data.wake = Some(EpisodeWake(tx.clone()));
            data.directory = crate::settings::Settings::path()
                .ok()
                .map(|path| path.with_file_name("Episodes"));
        }
        let feed = recorder.clone();
        let thread = thread::Builder::new()
            .name("system-monitor".into())
            .spawn(move || run(rx, out, ctx, interval, hwinfo, history, feed))?;
        Ok(Self {
            mailbox,
            commands: tx,
            recorder,
            thread: Some(thread),
        })
    }
    pub fn take(&self) -> Option<Sample> {
        self.mailbox.lock().unwrap().take()
    }
    pub fn interval(&self, delay: Option<Duration>) {
        let _ = self.commands.send(Command::Interval(delay));
    }
    pub fn refresh(&self) -> bool {
        self.commands.send(Command::Refresh).is_ok()
    }
    pub fn hwinfo_fallback(&self, enabled: bool) {
        let _ = self.commands.send(Command::Hwinfo(enabled));
    }
    pub fn hardware_sample(&self) -> Option<Receiver<Snapshot>> {
        let (tx, rx) = mpsc::channel();
        self.commands.send(Command::Hardware(tx)).ok()?;
        Some(rx)
    }
    pub fn check_hotspot(&self) -> Option<Receiver<Report>> {
        let (tx, rx) = mpsc::channel();
        self.commands.send(Command::Hotspot(tx)).ok()?;
        Some(rx)
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Stop);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
fn run(
    rx: Receiver<Command>,
    mailbox: Arc<Mutex<Option<Sample>>>,
    ctx: egui::Context,
    mut delay: Option<Duration>,
    hwinfo: bool,
    mut history: impl FnMut(&[Record]),
    recorder: crate::performance::diagnosis::Shared,
) {
    let _com = Com::new();
    let mut collector = Collector::default();
    collector.inspect_paging(true);
    let mut monitor = Monitor::new();
    monitor.set_hwinfo_fallback(hwinfo);
    let mut pending: Option<Instant> = None;
    let mut deferred = std::collections::VecDeque::new();
    // Prime PDH delta counters, async disk probes, and hardware sensor refresh
    // before publishing the first sample so even a paused launch shows real values.
    {
        let mut prime = monitor.sample();
        let _ = collector.sample_with_paging(&mut prime);
        let warmup_end = Instant::now() + Duration::from_millis(500);
        loop {
            let remaining = warmup_end.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            match rx.recv_timeout(remaining) {
                Ok(Command::Stop) | Err(RecvTimeoutError::Disconnected) => return,
                Ok(Command::Refresh) => break,
                Ok(cmd) => deferred.push_back(cmd),
                Err(RecvTimeoutError::Timeout) => break,
            }
        }
    }
    'monitor: loop {
        let cycle = std::time::Instant::now();
        let mut clock = Default::default();
        unsafe {
            windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut clock);
        }
        let mut hardware = monitor.sample();
        let processes = collector.sample_with_paging(&mut hardware);
        recorder.lock().unwrap().ingest(&hardware);
        if let Ok(rows) = &processes {
            history(rows);
        }
        *mailbox.lock().unwrap() = Some(Sample {
            processes,
            hardware,
            clock,
        });
        ctx.request_repaint();
        loop {
            let deadline = pending.map(|at| at + crate::performance::diagnosis::WING);
            if let Some(mark) = pending
                && deadline.is_some_and(|end| Instant::now() >= end)
            {
                crate::performance::diagnosis::save_episode(&recorder, mark);
                pending = None;
                ctx.request_repaint();
                continue;
            }
            let next_sample = delay.map(|d| cycle + d);
            let next = next_sample.into_iter().chain(deadline).min();
            let cmd = if let Some(cmd) = deferred.pop_front() {
                cmd
            } else {
                match next {
                    Some(end) => {
                        match rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
                            Ok(c) => c,
                            Err(RecvTimeoutError::Timeout) if Some(end) == deadline => continue,
                            Err(RecvTimeoutError::Timeout) => break,
                            Err(RecvTimeoutError::Disconnected) => break 'monitor,
                        }
                    }
                    None => match rx.recv() {
                        Ok(c) => c,
                        Err(_) => break 'monitor,
                    },
                }
            };
            match cmd {
                Command::Stop => break 'monitor,
                Command::Archive(at) => {
                    if let Some(previous) = pending.replace(at) {
                        crate::performance::diagnosis::save_episode(&recorder, previous);
                    }
                }
                Command::Refresh => break,
                Command::Hwinfo(enabled) => {
                    monitor.set_hwinfo_fallback(enabled);
                }
                Command::Hotspot(reply) => {
                    let _ = reply.send(monitor.check_hotspot());
                    ctx.request_repaint();
                }
                Command::Hardware(reply) => {
                    let _ = reply.send(monitor.sample());
                    ctx.request_repaint();
                }
                Command::Interval(new) => {
                    delay = new;
                    if new.is_some() {
                        break;
                    }
                }
            }
        }
    }
    if let Some(mark) = pending {
        crate::performance::diagnosis::save_episode(&recorder, mark);
    }
}
struct Com(bool);
impl Com {
    fn new() -> Self {
        use windows_sys::Win32::System::Com::*;
        Self(unsafe { CoInitializeEx(std::ptr::null(), COINIT_MULTITHREADED as u32) } >= 0)
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            unsafe { windows_sys::Win32::System::Com::CoUninitialize() }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explicit_hotspot_works_with_periodic_monitoring_paused_and_does_not_publish_a_history_sample()
     {
        let worker = Worker::new(egui::Context::default(), None, false, |_| {}).unwrap();
        let request = || {
            worker
                .check_hotspot()
                .unwrap()
                .recv_timeout(Duration::from_secs(30))
                .unwrap()
        };
        let first = request();
        assert!(worker.take().is_some()); // The worker's initial snapshot.
        let next = request();
        assert!(next.checked_ms >= first.checked_ms);
        assert!(worker.take().is_none()); // Neither manual request advanced periodic monitoring.
        let hardware = worker
            .hardware_sample()
            .unwrap()
            .recv_timeout(Duration::from_secs(30))
            .unwrap();
        assert!(!hardware.resources.is_empty());
        assert!(worker.take().is_none()); // A paused soak samples only its own telemetry.
    }

    #[test]
    fn paused_worker_publishes_populated_delta_counters_on_first_sample() {
        let worker = Worker::new(egui::Context::default(), None, false, |_| {}).unwrap();
        let deadline = Instant::now() + Duration::from_secs(15);
        let sample = loop {
            if let Some(sample) = worker.take() {
                break sample;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for initial sample"
            );
            thread::sleep(Duration::from_millis(25));
        };
        assert!(
            sample
                .hardware
                .cpu_percent
                .is_some_and(|v| (0.0..=100.0).contains(&v)),
            "first paused sample should already have CPU delta: {:?}",
            sample.hardware.cpu_percent
        );
        assert!(
            sample
                .hardware
                .memory_percent
                .is_some_and(|v| (0.0..=100.0).contains(&v)),
            "first paused sample should have memory percent"
        );
    }
}
