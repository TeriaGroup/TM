use super::{
    Histories,
    lab::window_stats,
    workspace::{DashboardTile, MetricRef, resolve_metric},
};
use std::{
    fs::{self, File},
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};
use tm_windows::performance::{Snapshot, Unit};

#[derive(Clone, Copy, Debug)]
pub(super) struct SessionStat {
    pub count: usize,
    pub min: f64,
    pub mean: f64,
    pub max: f64,
    #[allow(dead_code)]
    pub last: Option<f64>,
}

impl Default for SessionStat {
    fn default() -> Self {
        Self {
            count: 0,
            min: f64::INFINITY,
            mean: 0.0,
            max: f64::NEG_INFINITY,
            last: None,
        }
    }
}

impl SessionStat {
    fn push(&mut self, value: Option<f64>) {
        let Some(v) = value.filter(|v| v.is_finite()) else {
            self.last = None;
            return;
        };
        self.count += 1;
        self.min = self.min.min(v);
        self.max = self.max.max(v);
        self.mean += (v - self.mean) / self.count as f64;
        self.last = Some(v);
    }
}

struct ActiveSession {
    file: BufWriter<File>,
    path: PathBuf,
    started: Instant,
    columns: Vec<MetricRef>,
    headers: Vec<(String, Option<Unit>)>,
    stats: Vec<SessionStat>,
    rows: usize,
}

#[derive(Default)]
pub(super) struct SensorRecorder {
    session: Option<ActiveSession>,
    pub last_saved: Option<(PathBuf, usize, Duration)>,
    pub last_summary: Option<String>,
    pub error: Option<String>,
}

fn local_timestamp() -> (String, String) {
    let mut t = windows_sys::Win32::Foundation::SYSTEMTIME::default();
    unsafe {
        windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t);
    }
    let file_part = format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    );
    let row_part = format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds
    );
    (file_part, row_part)
}

fn csv_escape(cell: &str) -> String {
    if cell.contains([',', '"', '\r', '\n']) {
        format!("\"{}\"", cell.replace('"', "\"\""))
    } else {
        cell.to_owned()
    }
}

impl SensorRecorder {
    pub fn active(&self) -> bool {
        self.session.is_some()
    }

    pub fn elapsed(&self) -> Option<Duration> {
        self.session.as_ref().map(|s| s.started.elapsed())
    }

    pub fn row_count(&self) -> usize {
        self.session.as_ref().map_or(0, |s| s.rows)
    }

    pub fn clear_notice(&mut self) {
        self.last_saved = None;
        self.error = None;
    }

    pub fn start(&mut self, tiles: &[DashboardTile], s: &Snapshot, dir: Option<PathBuf>) {
        self.stop();
        self.error = None;
        self.last_saved = None;
        if tiles.is_empty() {
            self.error = Some("Добавьте хотя бы один датчик на Сводку перед записью.".into());
            return;
        }
        let Some(base_dir) = dir.or_else(|| {
            crate::settings::Settings::path()
                .ok()
                .map(|p| p.with_file_name("SensorLogs"))
        }) else {
            self.error = Some("Недоступен каталог для сохранения журнала датчиков.".into());
            return;
        };
        if let Err(e) = fs::create_dir_all(&base_dir) {
            self.error = Some(e.to_string());
            return;
        }
        let (file_stamp, _) = local_timestamp();
        let path = base_dir.join(format!("tm-sensors-{file_stamp}.csv"));
        let file = match File::create(&path) {
            Ok(f) => f,
            Err(e) => {
                self.error = Some(e.to_string());
                return;
            }
        };
        let mut writer = BufWriter::new(file);
        let mut columns = Vec::with_capacity(tiles.len());
        let mut headers = Vec::with_capacity(tiles.len());
        let mut header_line = String::from("\u{FEFF}time,elapsed_s");
        for tile in tiles {
            let (label, unit) = match resolve_metric(s, &tile.metric) {
                Some(m) => (
                    format!(
                        "{} · {}",
                        m.resource_title,
                        tm_windows::i18n::translate(&m.series.label)
                    ),
                    Some(m.series.unit),
                ),
                None => (
                    format!(
                        "{} · {}",
                        tile.metric.resource_key,
                        if tile.metric.fallback_label.is_empty() {
                            tile.metric.metric_key.as_str()
                        } else {
                            tile.metric.fallback_label.as_str()
                        }
                    ),
                    None,
                ),
            };
            let full = match unit {
                Some(u) => format!("{label} ({})", u.base_symbol()),
                None => label.clone(),
            };
            header_line.push(',');
            header_line.push_str(&csv_escape(&full));
            columns.push(tile.metric.clone());
            headers.push((label, unit));
        }
        header_line.push('\n');
        if let Err(e) = writer.write_all(header_line.as_bytes()) {
            self.error = Some(e.to_string());
            return;
        }
        let count = columns.len();
        self.session = Some(ActiveSession {
            file: writer,
            path,
            started: Instant::now(),
            columns,
            headers,
            stats: vec![SessionStat::default(); count],
            rows: 0,
        });
        self.ingest(s);
    }

    pub fn ingest(&mut self, s: &Snapshot) {
        let Some(session) = &mut self.session else {
            return;
        };
        let (_, stamp) = local_timestamp();
        let elapsed = session.started.elapsed().as_secs_f64();
        let mut line = format!("{stamp},{elapsed:.3}");
        for (i, col) in session.columns.iter().enumerate() {
            let value = resolve_metric(s, col)
                .and_then(|m| m.series.value)
                .filter(|v| v.is_finite());
            session.stats[i].push(value);
            line.push(',');
            if let Some(v) = value {
                line.push_str(&format!("{v:.4}"));
            }
        }
        line.push('\n');
        if let Err(e) = session.file.write_all(line.as_bytes()) {
            self.error = Some(e.to_string());
            self.stop();
            return;
        }
        session.rows += 1;
        if session.rows.is_multiple_of(5) {
            let _ = session.file.flush();
        }
    }

    pub fn stop(&mut self) {
        let Some(mut session) = self.session.take() else {
            return;
        };
        let _ = session.file.flush();
        let elapsed = session.started.elapsed();
        let mut lines = vec!["Показатель\tМин.\tСред.\tМакс.\tЗамеров".to_owned()];
        for ((label, unit), stat) in session.headers.iter().zip(&session.stats) {
            if stat.count == 0 {
                lines.push(format!("{label}\t—\t—\t—\t0"));
            } else {
                let fmt = |v: f64| match unit {
                    Some(u) => u.format(Some(v)),
                    None => format!("{v:.2}"),
                };
                lines.push(format!(
                    "{label}\t{}\t{}\t{}\t{}",
                    fmt(stat.min),
                    fmt(stat.mean),
                    fmt(stat.max),
                    stat.count
                ));
            }
        }
        self.last_summary = Some(lines.join("\r\n"));
        self.last_saved = Some((session.path, session.rows, elapsed));
    }

    pub fn session_stat(&self, target: &MetricRef) -> Option<SessionStat> {
        let session = self.session.as_ref()?;
        let idx = session.columns.iter().position(|c| {
            c.resource_key == target.resource_key && c.metric_key == target.metric_key
        })?;
        let stat = session.stats[idx];
        (stat.count > 0).then_some(stat)
    }

    pub fn export_window_csv(
        tiles: &[DashboardTile],
        s: &Snapshot,
        history: &Histories,
        seconds: u32,
    ) -> String {
        let mut lines =
            vec!["Устройство\tПоказатель\tТекущее\tМин.\tСред.\tМакс.\tИсточник".to_owned()];
        for tile in tiles {
            let Some(m) = resolve_metric(s, &tile.metric) else {
                lines.push(format!(
                    "{}\t{}\t—\t—\t—\t—\t",
                    tile.metric.resource_key, tile.metric.metric_key
                ));
                continue;
            };
            let current = m.series.unit.format(m.series.value);
            let (min, mean, max) = history
                .get(&m.resource_key)
                .and_then(|h| h.get(&m.series.key))
                .and_then(|pts| window_stats(pts, s.at, seconds))
                .map_or(
                    ("—".into(), "—".into(), "—".into()),
                    |(_, [lo, avg, hi])| {
                        (
                            m.series.unit.format(Some(lo)),
                            m.series.unit.format(Some(avg)),
                            m.series.unit.format(Some(hi)),
                        )
                    },
                );
            lines.push(format!(
                "{}\t{}\t{current}\t{min}\t{mean}\t{max}\t{}",
                m.resource_title,
                tm_windows::i18n::translate(&m.series.label),
                m.source.unwrap_or("")
            ));
        }
        lines.join("\r\n")
    }

    pub fn open_folder(path: &Path) {
        let _ = Command::new("explorer.exe")
            .arg(format!("/select,{}", path.display()))
            .spawn();
    }
}

impl Drop for SensorRecorder {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::performance::workspace::{TileStyle, tests::sample_snapshot};

    #[test]
    fn recorder_writes_utf8_bom_csv_and_tracks_min_mean_max() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = sample_snapshot();
        let tiles = vec![
            DashboardTile {
                metric: MetricRef {
                    resource_key: "cpu".into(),
                    metric_key: "total".into(),
                    fallback_label: "Использование".into(),
                },
                style: TileStyle::Chart,
                wide: false,
            },
            DashboardTile {
                metric: MetricRef {
                    resource_key: "cpu".into(),
                    metric_key: "cpu-0-power".into(),
                    fallback_label: "Мощность".into(),
                },
                style: TileStyle::Compact,
                wide: false,
            },
        ];

        let mut rec = SensorRecorder::default();
        rec.start(&tiles, &s, Some(dir.path().to_owned()));
        assert!(rec.active());
        assert_eq!(rec.row_count(), 1);

        s.resources[0].series[0].value = Some(53.0);
        s.resources[0].diagnostics.sensors[1].series.value = Some(100.0);
        rec.ingest(&s);
        assert_eq!(rec.row_count(), 2);

        let stat = rec.session_stat(&tiles[0].metric).unwrap();
        assert_eq!(stat.count, 2);
        assert!((stat.min - 27.0).abs() < 1e-6);
        assert!((stat.mean - 40.0).abs() < 1e-6);
        assert!((stat.max - 53.0).abs() < 1e-6);

        rec.stop();
        assert!(!rec.active());
        let (path, rows, _) = rec.last_saved.as_ref().unwrap();
        assert_eq!(*rows, 2);
        let text = fs::read_to_string(path).unwrap();
        assert!(text.starts_with("\u{FEFF}time,elapsed_s,"));
        let lines: Vec<_> = text.lines().collect();
        assert_eq!(lines.len(), 3);
        assert!(lines[1].contains("27.0000") && lines[1].contains("144.8000"));
        assert!(lines[2].contains("53.0000") && lines[2].contains("100.0000"));
        assert!(rec.last_summary.as_ref().unwrap().contains("2"));
        assert_eq!(csv_escape("a,b\"c"), "\"a,b\"\"c\"");
    }
}
