use super::*;
use std::{
    collections::BTreeMap,
    io::{self, Write},
    path::{Path, PathBuf},
};
use tm_windows::performance::Unit;

pub(super) struct Point {
    pub at: Instant,
    pub values: Vec<(String, Unit, Option<f64>)>,
}
impl Point {
    pub fn new(s: &Snapshot, available: Option<f64>, rates: Option<FileRate>) -> Self {
        let mut values = vec![
            ("Доступно ОЗУ".into(), Unit::Bytes, available),
            (
                "Чтение подкачки".into(),
                Unit::BytesPerSecond,
                rates.map(|r| r.read),
            ),
            (
                "Запись подкачки".into(),
                Unit::BytesPerSecond,
                rates.map(|r| r.write),
            ),
        ];
        for r in &s.resources {
            match r.kind {
                Kind::Cpu => values.extend(
                    r.series
                        .iter()
                        .filter(|m| m.key == "total" || m.key.starts_with("core-"))
                        .map(|m| (format!("ЦП · {}", m.label), m.unit, m.value)),
                ),
                Kind::Gpu => {
                    if let Some(m) = r.series.iter().find(|m| m.key == "busy") {
                        values.push((format!("{} · {}", r.title, r.key), m.unit, m.value));
                    }
                }
                Kind::Disk => values.push((
                    format!("{} · отклик ({})", r.title, r.key),
                    Unit::Milliseconds,
                    r.diagnostics.disk_latency_ms,
                )),
                _ => {}
            }
        }
        Self { at: s.at, values }
    }
}
#[derive(Clone)]
pub(super) struct Episode {
    pub stamp: String,
    pub saved: Option<Result<PathBuf, String>>,
    pub mark: Instant,
    pub points: Vec<Arc<Point>>,
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct EpisodeSummary {
    pub peak_cpu: Option<f64>,
    pub min_avail_ram: Option<f64>,
    pub peak_disk_ms: Option<f64>,
    pub peak_page_io: Option<f64>,
}

impl Episode {
    pub(super) fn summary(&self) -> EpisodeSummary {
        let mut out = EpisodeSummary::default();
        for p in &self.points {
            let mut io_sum = 0.0;
            let mut has_io = false;
            for (k, _, v) in &p.values {
                let Some(val) = *v else {
                    continue;
                };
                if k == "ЦП · Использование" {
                    out.peak_cpu = Some(out.peak_cpu.map_or(val, |prev| prev.max(val)));
                } else if k == "Доступно ОЗУ" {
                    out.min_avail_ram = Some(out.min_avail_ram.map_or(val, |prev| prev.min(val)));
                } else if k.contains("отклик (") || k.ends_with("отклик") {
                    out.peak_disk_ms = Some(out.peak_disk_ms.map_or(val, |prev| prev.max(val)));
                } else if k == "Чтение подкачки" || k == "Запись подкачки"
                {
                    io_sum += val;
                    has_io = true;
                }
            }
            if has_io {
                out.peak_page_io = Some(out.peak_page_io.map_or(io_sum, |prev| prev.max(io_sum)));
            }
        }
        out
    }
    pub fn seconds(&self, t: Instant) -> f64 {
        if t >= self.mark {
            (t - self.mark).as_secs_f64()
        } else {
            -(self.mark - t).as_secs_f64()
        }
    }
    pub fn report(&self) -> String {
        let mut columns = BTreeMap::new();
        for p in &self.points {
            for (k, u, _) in &p.values {
                columns.insert(k, *u);
            }
        }
        let mut out = String::new();
        crate::export::tsv_line(
            &mut out,
            std::iter::once(format!("От отметки {} (местное время), с", self.stamp)).chain(
                columns
                    .iter()
                    .map(|(k, u)| format!("{k}, {}", u.base_symbol())),
            ),
        );
        for p in &self.points {
            let values: HashMap<_, _> = p.values.iter().map(|(k, _, v)| (k, *v)).collect();
            crate::export::tsv_line(
                &mut out,
                std::iter::once(format!("{:.3}", self.seconds(p.at))).chain(columns.keys().map(
                    |k| {
                        values
                            .get(k)
                            .copied()
                            .flatten()
                            .map_or_else(|| "—".into(), |v| v.to_string())
                    },
                )),
            );
        }
        out
    }
    pub(super) fn save_in(&self, dir: &Path) -> io::Result<PathBuf> {
        if self.points.is_empty() {
            return Err(io::Error::other("За время записи не получено снимков."));
        }
        std::fs::create_dir_all(dir)?;
        let mut file = tempfile::Builder::new()
            .prefix(&format!("episode-{}-", self.stamp.replace(' ', "_")))
            .suffix(".tsv")
            .tempfile_in(dir)?;
        file.write_all(self.report().as_bytes())?;
        file.flush()?;
        Ok(file.keep()?.1)
    }
}
