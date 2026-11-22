use super::Disk;
use crate::performance::pnp;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::System::Ioctl::GUID_DEVINTERFACE_DISK;

struct Job {
    path: Vec<u16>,
    ticket: u64,
    disk: Option<Disk>,
}
#[derive(Default)]
struct Entry {
    disk: Option<Disk>,
    pending: Option<u64>,
    completed: Option<Instant>,
}

/// Disk handles, hubs and even geometry queries can block for a driver's full timeout.
/// The main sampler only reconciles PnP paths, submits work and consumes ready readings.
pub(in crate::performance) struct Inventory {
    entries: BTreeMap<Vec<u16>, Entry>,
    submit: SyncSender<Job>,
    replies: Receiver<(Job, Instant)>,
    ticket: u64,
}
impl Default for Inventory {
    fn default() -> Self {
        Self::with_probe(Disk::probe)
    }
}
impl Inventory {
    fn with_probe(
        probe: impl Fn(&[u16], Option<Disk>) -> Option<Disk> + Send + Sync + 'static,
    ) -> Self {
        let (submit, jobs) = mpsc::sync_channel::<Job>(16);
        let (answers, replies) = mpsc::channel();
        let jobs = Arc::new(Mutex::new(jobs));
        let probe = Arc::new(probe);
        // A slow or sleeping disk must not prevent other devices from publishing.
        for _ in 0..2 {
            let (jobs, probe, answers) = (jobs.clone(), probe.clone(), answers.clone());
            let _ = thread::Builder::new()
                .name("disk-telemetry".into())
                .spawn(move || {
                    loop {
                        let next = jobs.lock().unwrap().recv();
                        let Ok(mut job) = next else { return };
                        job.disk = probe(&job.path, job.disk);
                        if answers.send((job, Instant::now())).is_err() {
                            return;
                        }
                    }
                });
        }
        Self {
            entries: BTreeMap::new(),
            submit,
            replies,
            ticket: 0,
        }
    }

    pub fn update(&mut self) {
        self.update_paths(pnp::interfaces(&GUID_DEVINTERFACE_DISK, None));
    }

    fn update_paths(&mut self, paths: Vec<Vec<u16>>) {
        let now = Instant::now();
        let present: BTreeSet<_> = paths.into_iter().collect();
        self.entries.retain(|path, _| present.contains(path));
        for path in present {
            self.entries.entry(path).or_default();
        }
        while let Ok((reply, finished)) = self.replies.try_recv() {
            self.accept(reply, finished);
        }
        for (path, entry) in &mut self.entries {
            let interval = Duration::from_secs(if entry.disk.is_some() { 5 } else { 30 });
            if entry.pending.is_some()
                || entry
                    .completed
                    .is_some_and(|at| now.saturating_duration_since(at) < interval)
            {
                continue;
            }
            self.ticket = self.ticket.wrapping_add(1);
            let job = Job {
                path: path.clone(),
                ticket: self.ticket,
                disk: entry.disk.clone(),
            };
            if self.submit.try_send(job).is_err() {
                break;
            }
            entry.pending = Some(self.ticket);
        }
    }

    fn accept(&mut self, reply: Job, now: Instant) {
        if let Some(entry) = self.entries.get_mut(&reply.path)
            && entry.pending == Some(reply.ticket)
        {
            entry.disk = reply.disk;
            entry.pending = None;
            entry.completed = Some(now);
        }
    }

    pub fn disks(&self) -> impl Iterator<Item = &Disk> {
        self.entries.values().filter_map(|e| e.disk.as_ref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn blocked_disk_does_not_hold_up_other_samples_or_replace_a_new_attachment() {
        let (release, gate) = mpsc::channel();
        let (entered, waiting) = mpsc::channel();
        let gate = Mutex::new(gate);
        let slow = vec![1, 0];
        let fast = vec![2, 0];
        let mut inv = Inventory::with_probe(move |path, _| {
            if path[0] == 1 {
                let guard = gate.lock().unwrap();
                let _ = entered.send(());
                let _ = guard.recv_timeout(Duration::from_secs(3));
            }
            None
        });
        inv.update_paths(vec![slow.clone(), fast.clone()]);
        let old = inv.entries[&slow].pending.unwrap();
        waiting.recv_timeout(Duration::from_secs(2)).unwrap();
        let (done, finished) = inv
            .replies
            .recv_timeout(Duration::from_secs(2))
            .expect("independent disk must finish while the first is blocked");
        assert_eq!(done.path, fast);
        inv.accept(done, finished);
        inv.update_paths(vec![fast.clone()]);
        inv.update_paths(vec![slow.clone(), fast]);
        let new = inv.entries[&slow].pending.unwrap();
        assert_ne!(old, new);
        release.send(()).unwrap();
        let (late, finished) = inv.replies.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(late.ticket, old);
        inv.accept(late, finished);
        assert_eq!(inv.entries[&slow].pending, Some(new));
        release.send(()).unwrap();
        let (current, finished) = inv.replies.recv_timeout(Duration::from_secs(2)).unwrap();
        inv.accept(current, finished);
        assert!(inv.entries[&slow].pending.is_none());
    }
}
