//! Rolling measurements are recorded by the sampler even when the window is hidden.
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tm_windows::performance::{
    Kind, Snapshot,
    paging::{FileRate, IoStatus, Paging},
};

mod episode;
mod growth;
#[cfg(test)]
mod tests;
mod view;
pub(super) use view::View;
pub(crate) type Shared = Arc<Mutex<Recorder>>;
const MINUTE: Duration = Duration::from_secs(60);
pub(crate) const WING: Duration = Duration::from_secs(15);

struct Interval {
    at: Instant,
    duration: Option<Duration>,
    status: IoStatus,
    total: Option<FileRate>,
    issuers: Vec<(String, FileRate)>,
}
impl Interval {
    fn from(at: Instant, p: &Paging) -> Self {
        let total = (p.io == IoStatus::Live).then(|| p.rates()).flatten();
        let mut issuers = Vec::new();
        if let Some(sum) = total {
            for process in &p.processes {
                if let Some(r) = process.page_io.filter(|r| r.read + r.write > 0.) {
                    issuers.push((format!("{} ({})", process.name, process.key.pid), r));
                }
            }
            if let Some(rest) = p.unattributed(sum) {
                issuers.push(("Неизвестный инициатор".into(), rest));
            }
        }
        Self {
            at,
            duration: p.io_interval,
            total,
            status: p.io,
            issuers,
        }
    }
}

#[derive(Default, Clone, Copy)]
pub(super) struct LiveSummary {
    pub ram_used: Option<u64>,
    pub ram_total: Option<u64>,
    pub commit_used: Option<u64>,
    pub commit_limit: Option<u64>,
    pub pagefile_used: Option<u64>,
    pub pagefile_size: Option<u64>,
    pub compressed_orig: Option<u64>,
    pub compressed_ram: Option<u64>,
}

#[derive(Default, Clone)]
pub(crate) struct Recorder {
    pub(crate) wake: Option<crate::worker::EpisodeWake>,
    pub(crate) directory: Option<std::path::PathBuf>,
    pub(super) summary: LiveSummary,
    journal: VecDeque<Arc<Interval>>,
    last_publication: Option<u64>,
    apps: growth::History,
    recent: VecDeque<Arc<episode::Point>>,
    episodes: VecDeque<episode::Episode>,
    last: Option<Instant>,
    low_since: [Option<Instant>; 2],
}
impl Recorder {
    pub(crate) fn ingest(&mut self, s: &Snapshot) {
        if self.last.is_some_and(|t| s.at <= t) {
            return;
        }
        if self.last.is_none_or(|t| s.at - t > Duration::from_secs(10)) {
            self.low_since = [None; 2];
        }
        self.last = Some(s.at);
        let p = &s.paging;
        let used = s
            .resources
            .iter()
            .find(|r| r.kind == Kind::Memory)
            .and_then(|r| r.series.iter().find(|v| v.key == "used"));
        let physical = used.and_then(|v| Some((v.value?, v.limit.filter(|t| *t > 0.)?)));
        let committed = p.commit.zip(p.limit).filter(|(_, limit)| *limit > 0);
        let pf_totals = p.totals();
        self.summary = LiveSummary {
            ram_used: physical.map(|(u, _)| u.max(0.) as u64),
            ram_total: physical.map(|(_, t)| t.max(0.) as u64),
            commit_used: p.commit,
            commit_limit: p.limit,
            pagefile_used: pf_totals.map(|(u, _)| u),
            pagefile_size: pf_totals.map(|(_, s)| s),
            compressed_orig: p.compression.map(|c| c.original_bytes),
            compressed_ram: p.compression.map(|c| c.ram_used).or(p.compressed_ram),
        };
        for (start, low) in self.low_since.iter_mut().zip([
            physical.is_some_and(|(used, total)| used / total >= 0.95),
            committed.is_some_and(|(used, total)| u128::from(used) * 100 >= u128::from(total) * 95),
        ]) {
            if low {
                start.get_or_insert(s.at);
            } else {
                *start = None;
            }
        }
        self.journal.retain(|v| s.at - v.at <= MINUTE);
        let duplicate = p.publication_ms.is_some() && p.publication_ms == self.last_publication;
        self.last_publication = p.publication_ms;
        if !duplicate {
            self.journal.push_back(Arc::new(Interval::from(s.at, p)));
        }
        self.apps.ingest(s.at, &p.processes);
        let point = Arc::new(episode::Point::new(
            s,
            physical.map(|(used, total)| (total - used).max(0.)),
            (!duplicate && p.io == IoStatus::Live)
                .then(|| p.rates())
                .flatten(),
        ));
        for e in &mut self.episodes {
            if e.saved.is_none() && s.at.max(e.mark) - s.at.min(e.mark) <= WING {
                e.points.push(point.clone());
            }
        }
        self.recent.retain(|v| s.at - v.at <= WING);
        self.recent.push_back(point);
    }
    pub(crate) fn pressure(&self, now: Instant) -> Option<&'static str> {
        let at = self.last?;
        if now.saturating_duration_since(at) > Duration::from_secs(10) {
            return None;
        }
        match self
            .low_since
            .map(|t| t.is_some_and(|t| at - t >= Duration::from_secs(10)))
        {
            [true, true] => Some("Мало доступной ОЗУ и запаса выделяемой памяти Windows."),
            [true, false] => Some("Доступно не более 5 % физической ОЗУ."),
            [false, true] => Some("Выделено не менее 95 % лимита памяти Windows."),
            _ => None,
        }
    }
    pub(crate) fn mark(&mut self, at: Instant) {
        if self
            .episodes
            .front()
            .is_some_and(|e| at.saturating_duration_since(e.mark) <= WING)
        {
            return;
        }
        let points = self
            .recent
            .iter()
            .filter(|p| p.at.max(at) - p.at.min(at) <= WING)
            .cloned()
            .collect();
        let mut local = Default::default();
        unsafe {
            windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut local);
        }
        let stamp = format!(
            "{:04}-{:02}-{:02} {:02}-{:02}-{:02}",
            local.wYear, local.wMonth, local.wDay, local.wHour, local.wMinute, local.wSecond
        );
        self.episodes.push_front(episode::Episode {
            mark: at,
            points,
            stamp,
            saved: None,
        });
        self.episodes.truncate(8);
        if let Some(wake) = &self.wake {
            wake.arm(at);
        }
    }
}

pub(crate) fn save_episode(source: &Shared, mark: Instant) {
    let (entry, dir) = {
        let r = source.lock().unwrap();
        (
            r.episodes.iter().find(|e| e.mark == mark).cloned(),
            r.directory.clone(),
        )
    };
    if let Some(entry) = entry {
        let result = dir
            .ok_or_else(|| "Windows не предоставила каталог LocalAppData.".to_string())
            .and_then(|dir| entry.save_in(&dir).map_err(|e| e.to_string()));
        if let Some(e) = source
            .lock()
            .unwrap()
            .episodes
            .iter_mut()
            .find(|e| e.mark == mark)
        {
            e.saved = Some(result);
        }
    }
}
