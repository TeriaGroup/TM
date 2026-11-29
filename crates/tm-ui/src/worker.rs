use eframe::egui;
use std::{
    io,
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread::{self, JoinHandle},
    time::Duration,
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
    Refresh,
    Interval(Option<Duration>),
    Hwinfo(bool),
    Hotspot(Sender<Report>),
    Stop,
}
pub struct Worker {
    mailbox: Arc<Mutex<Option<Sample>>>,
    commands: Sender<Command>,
    thread: Option<JoinHandle<()>>,
    paging: Arc<std::sync::atomic::AtomicBool>,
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
        let paging = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let interest = paging.clone();
        let thread = thread::Builder::new()
            .name("system-monitor".into())
            .spawn(move || run(rx, out, ctx, interval, hwinfo, history, interest))?;
        Ok(Self {
            mailbox,
            commands: tx,
            paging,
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
    pub fn inspect_paging(&self, enabled: bool) {
        self.paging
            .store(enabled, std::sync::atomic::Ordering::Relaxed);
    }
    pub fn hwinfo_fallback(&self, enabled: bool) {
        let _ = self.commands.send(Command::Hwinfo(enabled));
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
    paging: Arc<std::sync::atomic::AtomicBool>,
) {
    let _com = Com::new();
    let mut collector = Collector::default();
    let mut monitor = Monitor::new();
    monitor.set_hwinfo_fallback(hwinfo);
    loop {
        let cycle = std::time::Instant::now();
        let mut clock = Default::default();
        unsafe {
            windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut clock);
        }
        let mut hardware = monitor.sample();
        collector.inspect_paging(paging.load(std::sync::atomic::Ordering::Relaxed));
        let processes = collector.sample_with_paging(&mut hardware);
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
            let cmd = match delay {
                Some(d) => match rx.recv_timeout(d.saturating_sub(cycle.elapsed())) {
                    Ok(c) => c,
                    Err(RecvTimeoutError::Timeout) => break,
                    Err(RecvTimeoutError::Disconnected) => return,
                },
                None => match rx.recv() {
                    Ok(c) => c,
                    Err(_) => return,
                },
            };
            match cmd {
                Command::Stop => return,
                Command::Refresh => break,
                Command::Hwinfo(enabled) => {
                    monitor.set_hwinfo_fallback(enabled);
                }
                Command::Hotspot(reply) => {
                    let _ = reply.send(monitor.check_hotspot());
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
    }
}
