use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    fs::{self, File, OpenOptions},
    io::{self, BufReader, BufWriter, Write},
    os::windows::fs::OpenOptionsExt,
    path::PathBuf,
    sync::mpsc::{self, Receiver, Sender},
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tm_windows::i18n::fmt_tr;

const DAY: u64 = 86400;
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct Usage {
    pub name: String,
    pub path: String,
    pub cpu: Option<u64>,
    pub disk: Option<u64>,
    pub network: Option<u64>,
}
impl Usage {
    fn merge(&mut self, rhs: &Usage) {
        for (left, right) in [
            (&mut self.cpu, rhs.cpu),
            (&mut self.disk, rhs.disk),
            (&mut self.network, rhs.network),
        ] {
            if let Some(v) = right {
                *left = Some(left.unwrap_or(0).saturating_add(v));
            }
        }
    }
}

type Bucket = HashMap<String, Usage>;
#[derive(Serialize, Deserialize)]
struct Archive {
    version: u32,
    started: u64,
    days: BTreeMap<u64, Bucket>,
}

impl Archive {
    fn new(time: u64) -> Self {
        Self {
            version: 1,
            started: time,
            days: BTreeMap::new(),
        }
    }
    fn retain(&mut self, time: u64) {
        let first = (time / DAY).saturating_sub(29);
        self.days.retain(|day, _| *day >= first);
    }
    fn add(&mut self, time: u64, rows: Vec<Usage>) {
        self.retain(time);
        let bucket = self.days.entry(time / DAY).or_default();
        for row in rows {
            bucket
                .entry(row.path.to_lowercase())
                .and_modify(|v| v.merge(&row))
                .or_insert(row);
        }
    }
    fn preview(&self, time: u64, notice: Option<String>) -> Preview {
        let first = (time / DAY).saturating_sub(29);
        let mut totals = Bucket::new();
        for bucket in self.days.range(first..=time / DAY).map(|(_, rows)| rows) {
            for (path, value) in bucket {
                totals
                    .entry(path.clone())
                    .and_modify(|v| v.merge(value))
                    .or_insert_with(|| value.clone());
            }
        }
        let mut rows: Vec<_> = totals.into_values().collect();
        rows.sort_unstable_by(|a, b| a.path.cmp(&b.path));
        Preview {
            rows,
            start: self.started.max(first * DAY),
            notice,
        }
    }
}

pub(super) struct Preview {
    pub rows: Vec<Usage>,
    pub start: u64,
    pub notice: Option<String>,
}

struct Disk {
    path: PathBuf,
    _lock: File,
}
impl Disk {
    fn open(path: PathBuf) -> io::Result<Self> {
        let dir = path
            .parent()
            .ok_or_else(|| io::Error::other("Путь журнала недоступен"))?;
        fs::create_dir_all(dir)?;
        // Windows share mode zero prevents concurrent writers across desktop sessions.
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .share_mode(0)
            .open(dir.join("app-history.lock"))?;
        Ok(Self { path, _lock: lock })
    }
    fn load(&self, time: u64) -> io::Result<Archive> {
        let file = match File::open(&self.path) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Archive::new(time)),
            Err(e) => return Err(e),
        };
        let mut archive: Archive =
            serde_json::from_reader(BufReader::new(file)).map_err(io::Error::other)?;
        if archive.version != 1 || archive.started == 0 {
            return Err(io::Error::other("Неизвестный формат журнала"));
        }
        archive.retain(time);
        Ok(archive)
    }
    fn save(&self, archive: &Archive) -> io::Result<()> {
        let temp = self.path.with_extension("json.tmp");
        let result = (|| {
            let mut output = BufWriter::new(File::create(&temp)?);
            serde_json::to_writer(&mut output, archive).map_err(io::Error::other)?;
            output.flush()?;
            output.get_ref().sync_all()?;
            drop(output);
            fs::rename(&temp, &self.path)
        })();
        if result.is_err() {
            let _ = fs::remove_file(temp);
        }
        result
    }
    fn back_up_unreadable(&self) -> io::Result<()> {
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_nanos();
        let backup = self.path.with_extension(format!("{time}.bak"));
        let mut from = File::open(&self.path)?;
        let mut to = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(backup)?;
        let bytes = io::copy(&mut from, &mut to)?;
        to.sync_all()?;
        if bytes != from.metadata()?.len() || bytes != to.metadata()?.len() {
            return Err(io::Error::other(
                "Не удалось проверить резервную копию журнала",
            ));
        }
        Ok(())
    }
}

enum Request {
    Sample(u64, Vec<Reading>),
    Preview,
    Reset(u64),
    Stop,
}

struct Reading {
    key: tm_core::ProcessKey,
    ticks: Option<u64>,
    usage: Usage,
}
#[derive(Default)]
struct Baseline {
    previous: HashMap<tm_core::ProcessKey, Option<u64>>,
    discard_disk: std::collections::HashSet<tm_core::ProcessKey>,
}
impl Baseline {
    fn deltas(&mut self, readings: Vec<Reading>) -> Vec<Usage> {
        let mut next = HashMap::with_capacity(readings.len());
        let mut rows = Vec::with_capacity(readings.len());
        for r in readings {
            let mut usage = r.usage;
            usage.cpu = r
                .ticks
                .zip(self.previous.get(&r.key).copied().flatten())
                .and_then(|(n, old)| n.checked_sub(old));
            if self.previous.is_empty() {
                usage.network = None;
            }
            if usage.disk.is_some() && self.discard_disk.remove(&r.key) {
                usage.disk = None;
            }
            next.insert(r.key, r.ticks);
            if usage.cpu.is_some() || usage.disk.is_some() || usage.network.is_some() {
                rows.push(usage);
            }
        }
        self.discard_disk.retain(|k| next.contains_key(k));
        self.previous = next;
        rows
    }
    fn reset(&mut self) {
        self.discard_disk.extend(self.previous.keys().copied());
        self.previous.clear();
    }
}

fn run(path: Option<PathBuf>, jobs: Receiver<Request>, views: Sender<Preview>) {
    let time = now();
    let disk = path
        .ok_or_else(|| io::Error::other("Каталог данных пользователя недоступен"))
        .and_then(Disk::open);
    let mut notice = disk
        .as_ref()
        .err()
        .map(|e| fmt_tr("Журнал хранится в памяти: {0}", &[e.to_string()]));
    let disk = disk.ok();
    let mut blocked = false;
    let mut archive = match disk.as_ref().map(|d| d.load(time)) {
        Some(Ok(v)) => v,
        Some(Err(e)) => {
            blocked = true;
            notice = Some(fmt_tr(
                "Существующий журнал не удалось прочитать. Новые данные хранятся в памяти до очистки: {0}",
                &[e.to_string()],
            ));
            Archive::new(time)
        }
        None => Archive::new(time),
    };
    let mut dirty = false;
    let mut baseline = Baseline::default();
    let mut last_save = Instant::now();
    while let Ok(job) = jobs.recv() {
        match job {
            Request::Sample(time, readings) => {
                let rows = baseline.deltas(readings);
                if !rows.is_empty() {
                    archive.add(time, rows);
                    dirty = true;
                }
            }
            Request::Preview => {
                let _ = views.send(archive.preview(now(), notice.clone()));
            }
            Request::Stop => break,
            Request::Reset(time) => {
                if blocked
                    && let Some(d) = &disk
                    && let Err(e) = d.back_up_unreadable()
                {
                    notice = Some(fmt_tr(
                        "Не удалось сохранить исходный файл. Очистка отменена: {0}",
                        &[e.to_string()],
                    ));
                    let _ = views.send(archive.preview(time, notice.clone()));
                    continue;
                }
                archive = Archive::new(time);
                baseline.reset();
                blocked = false;
                dirty = true;
                if disk.is_some() {
                    notice = None;
                }
                if let Some(d) = &disk {
                    match d.save(&archive) {
                        Ok(()) => dirty = false,
                        Err(e) => {
                            notice = Some(fmt_tr(
                                "Не удалось сохранить очищенный журнал: {0}",
                                &[e.to_string()],
                            ))
                        }
                    }
                }
                let _ = views.send(archive.preview(time, notice.clone()));
            }
        }
        if dirty
            && !blocked
            && let Some(d) = &disk
            && last_save.elapsed() >= Duration::from_secs(30)
        {
            match d.save(&archive) {
                Ok(()) => {
                    dirty = false;
                    notice = None;
                }
                Err(e) => {
                    notice = Some(fmt_tr("Не удалось сохранить журнал: {0}", &[e.to_string()]))
                }
            }
            last_save = Instant::now();
        }
    }
    if dirty
        && !blocked
        && let Some(d) = disk
    {
        let _ = d.save(&archive);
    }
}

pub(super) struct Recorder {
    jobs: Option<Sender<Request>>,
    views: Receiver<Preview>,
    thread: Option<JoinHandle<()>>,
}
impl Default for Recorder {
    fn default() -> Self {
        let (jobs, requests) = mpsc::channel();
        let (views, results) = mpsc::channel();
        #[cfg(not(test))]
        let path = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .map(|dir| dir.join("TM-TaskManager/app-history.json"));
        #[cfg(test)]
        let path = None;
        let thread = thread::Builder::new()
            .name("app-history".into())
            .spawn(move || run(path, requests, views))
            .ok();
        Self {
            jobs: Some(jobs),
            views: results,
            thread,
        }
    }
}
impl Recorder {
    pub fn feed(&self) -> impl FnMut(&[tm_windows::details::Record]) + Send + 'static + use<> {
        let sender = self.jobs.clone();
        move |records| {
            if let Some(tx) = &sender {
                let rows = records
                    .iter()
                    .filter(|r| r.key.created_at.is_some() && r.key.pid != 0)
                    .map(|r| Reading {
                        key: r.key,
                        ticks: r.cpu_ticks,
                        usage: Usage {
                            name: r.display_name.clone(),
                            path: r.path.as_ref().unwrap_or(&r.name).clone(),
                            disk: r.disk_delta,
                            network: r
                                .network_bps
                                .zip(r.sample_seconds)
                                .map(|(rate, dt)| (rate * dt).round() as u64),
                            cpu: None,
                        },
                    })
                    .collect();
                let _ = tx.send(Request::Sample(now(), rows));
            }
        }
    }
    pub fn reset(&self) {
        if let Some(tx) = &self.jobs {
            let _ = tx.send(Request::Reset(now()));
        }
    }
    pub fn refresh(&self) {
        if let Some(tx) = &self.jobs {
            let _ = tx.send(Request::Preview);
        }
    }
    pub fn view(&self) -> Option<Preview> {
        if self.thread.is_none() {
            return Some(Preview {
                rows: Vec::new(),
                start: now(),
                notice: Some("Поток журнала недоступен".into()),
            });
        }
        self.views.try_iter().last()
    }
}
impl Drop for Recorder {
    fn drop(&mut self) {
        if let Some(tx) = self.jobs.take() {
            let _ = tx.send(Request::Stop);
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

pub(super) fn format_stamp(time: u64) -> String {
    use windows_sys::Win32::{
        Foundation::{FILETIME, SYSTEMTIME},
        System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime},
    };
    let ticks = time
        .saturating_mul(10_000_000)
        .saturating_add(116_444_736_000_000_000);
    let file = FILETIME {
        dwHighDateTime: (ticks >> 32) as u32,
        dwLowDateTime: ticks as u32,
    };
    let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    if unsafe { FileTimeToSystemTime(&file, &mut utc) } == 0
        || unsafe { SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) } == 0
    {
        return String::from("начала наблюдений");
    }
    format!(
        "{:02}.{:02}.{} {:02}:{:02}",
        local.wDay, local.wMonth, local.wYear, local.wHour, local.wMinute
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn records_all_samples_without_ui_polling_and_resets_measurement_baselines() {
        let sample = |ticks, disk| {
            Request::Sample(
                now(),
                vec![Reading {
                    key: tm_core::ProcessKey {
                        pid: 19,
                        created_at: Some(42),
                    },
                    ticks: Some(ticks),
                    usage: Usage {
                        name: "example".into(),
                        path: "example.exe".into(),
                        disk,
                        network: Some(2),
                        ..Default::default()
                    },
                }],
            )
        };
        let (tx, rx) = mpsc::channel();
        let (views, previews) = mpsc::channel();
        for job in [
            sample(300, None),
            sample(310, Some(40)),
            sample(330, None),
            Request::Preview,
            Request::Reset(now()),
            sample(340, None),
            sample(350, Some(75)),
            sample(360, Some(12)),
            Request::Preview,
        ] {
            tx.send(job).unwrap();
        }
        drop(tx);
        run(None, rx, views);
        let first = previews.recv().unwrap();
        let cleared = previews.recv().unwrap();
        let after = previews.recv().unwrap();
        assert_eq!(
            (first.rows[0].cpu, first.rows[0].network, first.rows[0].disk),
            (Some(30), Some(4), Some(40))
        );
        assert!(cleared.rows.is_empty());
        assert_eq!(
            (after.rows[0].cpu, after.rows[0].network, after.rows[0].disk),
            (Some(20), Some(4), Some(12))
        );
    }
    #[test]
    fn retains_thirty_days_and_merges_only_available_values() {
        let mut data = Archive::new(DAY);
        let sample = |v| Usage {
            name: "x".into(),
            path: "C:/X.exe".into(),
            cpu: Some(v),
            ..Usage::default()
        };
        data.add(DAY, vec![sample(1)]);
        data.add(2 * DAY, vec![sample(4)]);
        data.add(31 * DAY + 10, vec![sample(6), sample(5)]);
        let encoded = serde_json::to_vec(&data).unwrap();
        let decoded: Archive = serde_json::from_slice(&encoded).unwrap();
        let view = decoded.preview(31 * DAY + 10, None);
        assert_eq!(view.start, 2 * DAY);
        assert_eq!(view.rows[0].cpu, Some(15));
        assert_eq!(view.rows[0].network, None);
    }
}
