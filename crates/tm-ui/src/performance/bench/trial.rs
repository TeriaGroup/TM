use std::time::Duration;
use tm_windows::i18n::{fmt_tr, tr};
use tm_windows::performance::benchmark::{Failure, Mode, Operation, WorkerCpu};

pub(super) const MIB: usize = 1 << 20;
pub(super) const SIZES: [usize; 5] = [64, 128, 256, 512, 1024];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Settings {
    pub mode: Mode,
    pub mib: usize,
    pub threads: usize,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            mode: Mode::Speed,
            mib: 256,
            threads: 1,
        }
    }
}
impl Settings {
    pub fn ram_size(self, cache: usize, available: Option<u64>) -> Option<usize> {
        if self.mib * MIB > cache {
            return None;
        }
        SIZES
            .into_iter()
            .find(|&n| n * MIB > cache && tm_windows::performance::benchmark::fits(n, available))
    }
}
pub(super) fn title(mode: Mode) -> &'static str {
    let text = match mode {
        Mode::Speed => "Только скорость",
        Mode::Quick => "С проверкой данных",
        Mode::Extended => "Расширенная проверка",
    };
    tr(text)
}
pub(super) fn number(v: f64, digits: usize) -> String {
    format!("{v:.digits$}").replace('.', ",")
}
pub(super) struct Row {
    pub level: &'static str,
    pub bytes: usize,
    pub cells: [Option<f64>; 4],
}
impl Row {
    pub fn value(&self, op: Operation) -> String {
        self.cells[op as usize].map_or_else(
            || "—".into(),
            |v| number(v, if op == Operation::Latency { 1 } else { 2 }),
        )
    }
}
pub(super) struct Trial {
    pub settings: Settings,
    pub id: u64,
    pub cpu: Option<WorkerCpu>,
    pub caches: [Option<usize>; 3],
    pub rows: Vec<Row>,
    pub end: Option<(Finish, Duration)>,
    pub phase: String,
    pub steps: (usize, usize),
}
pub(super) enum Finish {
    Complete,
    Cancelled,
    Failed(String),
}
impl From<Result<(), Failure>> for Finish {
    fn from(r: Result<(), Failure>) -> Self {
        match r {
            Ok(()) => Self::Complete,
            Err(Failure::Cancelled) => Self::Cancelled,
            Err(e) => Self::Failed(e.to_string()),
        }
    }
}
impl Trial {
    pub fn new(settings: Settings, id: u64) -> Self {
        Self {
            settings,
            id,
            cpu: None,
            caches: [None; 3],
            rows: Vec::new(),
            end: None,
            phase: "Запуск рабочего потока".into(),
            steps: (0, 0),
        }
    }
    pub fn reading(&mut self, level: &'static str, bytes: usize, op: Operation, value: f64) {
        let i = self
            .rows
            .iter()
            .position(|r| (r.level, r.bytes) == (level, bytes))
            .unwrap_or_else(|| {
                self.rows.push(Row {
                    level,
                    bytes,
                    cells: [None; 4],
                });
                self.rows.len() - 1
            });
        self.rows[i].cells[op as usize] = (value.is_finite() && value > 0.).then_some(value);
    }
    pub fn completed(&self) -> bool {
        matches!(self.end, Some((Finish::Complete, _)))
    }
    pub fn cache_capacity(&self, row: &Row) -> Option<usize> {
        match row.level {
            "L1D" => self.caches[0],
            "L2" => self.caches[1],
            "L3" => self.caches[2],
            _ => None,
        }
    }
    pub fn buffer(&self) -> Option<&Row> {
        self.rows
            .iter()
            .find(|r| r.bytes == self.settings.mib * MIB)
    }
    pub fn configuration(&self) -> String {
        let cpu = if self.settings.threads > 1 {
            fmt_tr("потоков: {0}", &[self.settings.threads.to_string()])
        } else {
            self.cpu.map_or_else(
                || tr("один поток, привязка не подтверждена").into(),
                |c| {
                    fmt_tr(
                        "1 поток · логический ЦП {0}:{1}",
                        &[c.group.to_string(), c.number.to_string()],
                    )
                },
            )
        };
        fmt_tr(
            "№{0} · {1} · {2} МиБ · {3}",
            &[
                self.id.to_string(),
                title(self.settings.mode).to_string(),
                self.settings.mib.to_string(),
                cpu,
            ],
        )
    }
    pub fn status(&self) -> String {
        match &self.end {
            None => fmt_tr("Выполняется: {0}", &[self.phase.clone()]),
            Some((Finish::Complete, elapsed)) => {
                let s = number(elapsed.as_secs_f64(), 1);
                if self.settings.mode == Mode::Speed {
                    fmt_tr(
                        "Скорость измерена за {0} с. Проверка целостности не запускалась.",
                        &[s],
                    )
                } else {
                    fmt_tr(
                        "Завершено за {0} с. В проверенном буфере ({1} МиБ) ошибок не найдено.",
                        &[s, self.settings.mib.to_string()],
                    )
                }
            }
            Some((Finish::Cancelled, _)) => {
                tr("Остановлено. Показаны только завершённые измерения.").into()
            }
            Some((Finish::Failed(message), _)) => message.clone(),
        }
    }
    pub fn comparable(&self, other: &Self) -> bool {
        (self.cpu.is_some() || self.settings.threads > 1)
            && self.cpu == other.cpu
            && self.caches == other.caches
            && self.settings == other.settings
            && other.completed()
            && self
                .buffer()
                .zip(other.buffer())
                .is_some_and(|(a, b)| a.level == b.level && a.bytes == b.bytes)
    }
    pub fn difference(&self, other: &Self, op: Operation) -> Option<String> {
        if !self.comparable(other) {
            return None;
        }
        let new = self.buffer()?.cells[op as usize]?;
        let old = other.buffer()?.cells[op as usize]?;
        let delta = (new / old - 1.) * 100.;
        delta
            .is_finite()
            .then(|| format!("{delta:+.1} %").replace('.', ","))
    }
    pub fn report(&self, previous: Option<&Self>) -> String {
        let mut lines = vec![
            tr("TM · тест памяти и кэша").into(),
            self.configuration(),
            self.status(),
        ];
        if self.settings.threads > 1 {
            lines.push(tr("Буфер разделён между потоками. Скорость суммарная; попадание в указанный уровень кэша не проверяется.").into());
        }
        lines.push(
            tr("Набор\tКэш опорного ЦП, байт\tБуфер теста, байт\tЧтение, ГиБ/с\tЗапись, ГиБ/с\tКопирование, ГиБ/с\tЗадержка, нс")
                .into(),
        );
        for row in &self.rows {
            lines.push(format!(
                "{}\t{}\t{}\t{}",
                row.level,
                self.cache_capacity(row)
                    .map_or_else(|| "—".into(), |n| n.to_string()),
                row.bytes,
                Operation::ALL.map(|op| row.value(op)).join("\t")
            ));
        }
        if let Some(prev) = previous.filter(|p| self.comparable(p)) {
            lines.push(fmt_tr(
                "Изменение для буфера к №{0} (для задержки меньше — лучше):",
                &[prev.id.to_string()],
            ));
            lines.extend(
                Operation::ALL.into_iter().filter_map(|op| {
                    Some(format!("{}\t{}", op.label(), self.difference(prev, op)?))
                }),
            );
        }
        lines.join("\r\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn result(id: u64, mode: Mode, read: f64) -> Trial {
        let mut t = Trial::new(
            Settings {
                mode,
                mib: 64,
                ..Default::default()
            },
            id,
        );
        t.cpu = Some(WorkerCpu {
            group: 0,
            number: 3,
        });
        t.reading("ОЗУ", 64 * MIB, Operation::Read, read);
        t.end = Some((Finish::Complete, Duration::from_secs(1)));
        t
    }
    #[test]
    fn suggested_ram_buffer_must_exceed_the_cache_and_fit_the_available_budget() {
        let mut draft = Settings {
            mode: Mode::Speed,
            mib: 64,
            ..Default::default()
        };
        assert_eq!(draft.ram_size(96 * MIB, Some(512 << 20)), Some(128));
        assert_eq!(draft.ram_size(128 * MIB, Some(1024 << 20)), Some(256));
        assert_eq!(draft.ram_size(96 * MIB, Some((512 << 20) - 1)), None);
        assert_eq!(draft.ram_size(96 * MIB, None), None);
        draft.mib = 256;
        assert_eq!(draft.ram_size(96 * MIB, Some(u64::MAX)), None);
    }
    #[test]
    fn partial_run_compares_only_measured_cells_and_only_like_for_like() {
        let base = result(1, Mode::Speed, 20.);
        let mut now = result(2, Mode::Speed, 22.);
        now.end = Some((Finish::Cancelled, Duration::from_millis(300)));
        assert_eq!(
            now.difference(&base, Operation::Read).as_deref(),
            Some("+10,0 %")
        );
        let text = now.report(Some(&base));
        assert!(
            text.contains("Остановлено")
                && text.contains("22,00\t—\t—\t—")
                && !text.contains("ошибок не найдено")
        );
        assert!(!base.comparable(&now)); // cancellation never becomes a reference
        now.settings.mode = Mode::Extended;
        assert!(!now.comparable(&base));
        now.settings.mode = Mode::Speed;
        now.cpu = None;
        assert!(!now.comparable(&base));
        now.cpu = base.cpu;
        now.rows[0].level = "Буфер";
        assert!(!now.comparable(&base));
    }
}
