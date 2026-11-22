use crate::measures::{Metric, Number};
use std::rc::Rc;
use std::{
    cmp::{Ordering, Reverse},
    collections::{BTreeMap, btree_map::Entry},
    time::{Duration, Instant},
};
use tm_core::ProcessKey;
use tm_windows::details::Record;

struct Reading {
    counters: Rc<[Option<Number>]>,
    key: ProcessKey,
    name: String,
    exe: String,
    memory: Option<u64>,
    ticks: Option<u64>,
}
pub(super) struct Capture {
    pub at: Instant,
    pub clock: String,
    by_pid: BTreeMap<u32, Reading>,
}
impl Capture {
    pub fn count(&self) -> usize {
        self.by_pid.len()
    }
    fn new(records: &[Record], at: Instant, clock: String) -> Self {
        let mut by_pid = BTreeMap::<u32, Reading>::new();
        for r in records.iter().filter(|r| r.key.pid != 0) {
            match by_pid.entry(r.key.pid) {
                Entry::Vacant(e) => {
                    e.insert(Reading {
                        counters: Metric::ALL.iter().map(|m| m.read(r)).collect(),
                        key: r.key,
                        name: if r.display_name.is_empty() {
                            r.name.clone()
                        } else {
                            r.display_name.clone()
                        },
                        exe: r.name.clone(),
                        memory: r.memory,
                        ticks: r.cpu_ticks,
                    });
                }
                // An ambiguous observation must not produce a lifetime or resource delta.
                Entry::Occupied(mut e) => e.get_mut().key.created_at = None,
            }
        }
        Self { by_pid, at, clock }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Presence {
    Both,
    OnlyA,
    OnlyB,
}
impl Presence {
    pub fn label(self) -> &'static str {
        match self {
            Self::Both => "В обоих",
            Self::OnlyA => "Только A",
            Self::OnlyB => "Только B",
        }
    }
}
pub(super) struct Row {
    pub counters: [Option<Rc<[Option<Number>]>>; 2],
    pub key: ProcessKey,
    pub name: String,
    pub exe: String,
    pub presence: Presence,
    pub before: Option<u64>,
    pub after: Option<u64>,
    pub ticks: Option<u64>,
    search: String,
}
impl Row {
    fn new(
        reading: &Reading,
        presence: Presence,
        a: Option<&Reading>,
        b: Option<&Reading>,
    ) -> Self {
        let search = format!("{} {}", reading.name, reading.exe).to_lowercase();
        Self {
            key: reading.key,
            counters: [a.map(|r| r.counters.clone()), b.map(|r| r.counters.clone())],
            name: reading.name.clone(),
            exe: reading.exe.clone(),
            presence,
            search,
            before: a.and_then(|r| r.memory),
            after: b.and_then(|r| r.memory),
            ticks: a
                .and_then(|r| r.ticks)
                .zip(b.and_then(|r| r.ticks))
                .and_then(|(a, b)| b.checked_sub(a)),
        }
    }
    pub fn delta(&self) -> Option<i128> {
        Some(i128::from(self.after?) - i128::from(self.before?))
    }
}
#[derive(Default)]
pub(super) struct Difference {
    pub rows: Vec<Row>,
    pub both: usize,
    pub only_a: usize,
    pub only_b: usize,
    pub uncertain: usize,
}
impl Difference {
    fn between(a: &Capture, b: &Capture) -> Self {
        let mut out = Self::default();
        for (pid, l) in &a.by_pid {
            let right = b.by_pid.get(pid);
            if l.key.created_at.is_none() || right.is_some_and(|r| r.key.created_at.is_none()) {
                out.uncertain += 1;
                continue;
            }
            if let Some(r) = right
                && r.key == l.key
            {
                out.rows.push(Row::new(r, Presence::Both, Some(l), Some(r)));
                out.both += 1;
            } else {
                out.rows.push(Row::new(l, Presence::OnlyA, Some(l), None));
                out.only_a += 1;
                if let Some(r) = right {
                    out.rows.push(Row::new(r, Presence::OnlyB, None, Some(r)));
                    out.only_b += 1;
                }
            }
        }
        for (pid, r) in &b.by_pid {
            if a.by_pid.contains_key(pid) {
                continue;
            }
            if r.key.created_at.is_none() {
                out.uncertain += 1;
            } else {
                out.rows.push(Row::new(r, Presence::OnlyB, None, Some(r)));
                out.only_b += 1;
            }
        }
        out
    }
    pub fn visible(&self, text: &str, filter: Filter, sort: Sort) -> Vec<usize> {
        let text = text.trim().to_lowercase();
        let tokens: Vec<_> = text.split_whitespace().collect();
        let mut rows: Vec<_> = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                filter.accepts(r)
                    && tokens.iter().all(|t| {
                        if let Some(pid) = t.strip_prefix("pid:") {
                            pid.parse::<u32>().ok() == Some(r.key.pid)
                        } else if t.bytes().all(|b| b.is_ascii_digit()) {
                            t.parse::<u32>().ok() == Some(r.key.pid) || r.search.contains(t)
                        } else {
                            r.search.contains(t)
                        }
                    })
            })
            .map(|(i, _)| i)
            .collect();
        rows.sort_unstable_by(|&i, &j| {
            let (l, r) = (&self.rows[i], &self.rows[j]);
            let cmp = match sort {
                Sort::Growth => known(l.delta().map(Reverse), r.delta().map(Reverse)),
                Sort::Release => known(l.delta(), r.delta()),
                Sort::Cpu => known(l.ticks.map(Reverse), r.ticks.map(Reverse)),
                Sort::Pid => Ordering::Equal,
            };
            cmp.then_with(|| (l.key.pid, l.key.created_at).cmp(&(r.key.pid, r.key.created_at)))
        });
        rows
    }
    pub fn tsv(&self, visible: &[usize]) -> String {
        let mut lines=vec!["Процесс\tФайл\tPID\tВремя создания (FILETIME)\tНаличие\tОЗУ A (байт)\tОЗУ B (байт)\tИзменение ОЗУ (байт)\tПрирост времени ЦП (100 нс)".to_owned()];
        fn value<T: ToString>(v: Option<T>) -> String {
            v.map_or_else(|| "—".into(), |x| x.to_string())
        }
        for &i in visible {
            let r = &self.rows[i];
            lines.push(
                [
                    r.name.replace(['\r', '\n', '\t'], " "),
                    r.exe.replace(['\r', '\n', '\t'], " "),
                    r.key.pid.to_string(),
                    value(r.key.created_at),
                    r.presence.label().into(),
                    value(r.before),
                    value(r.after),
                    value(r.delta()),
                    value(r.ticks),
                ]
                .join("\t"),
            );
        }
        lines.join("\r\n")
    }
}
fn known<T: Ord>(a: Option<T>, b: Option<T>) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) => a.cmp(&b),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        _ => Ordering::Equal,
    }
}
#[derive(Default, Copy, Clone, PartialEq, Eq)]
pub(super) enum Filter {
    #[default]
    All,
    Growing,
    OnlyB,
    OnlyA,
    Both,
}
impl Filter {
    pub const ALL: [Self; 5] = [
        Self::All,
        Self::Growing,
        Self::OnlyB,
        Self::OnlyA,
        Self::Both,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "Все",
            Self::Growing => "Рост ОЗУ",
            Self::OnlyB => "Только B",
            Self::OnlyA => "Только A",
            Self::Both => "В обоих",
        }
    }
    fn accepts(self, r: &Row) -> bool {
        match self {
            Self::All => true,
            Self::Growing => r.delta().is_some_and(|x| x > 0),
            Self::OnlyB => r.presence == Presence::OnlyB,
            Self::OnlyA => r.presence == Presence::OnlyA,
            Self::Both => r.presence == Presence::Both,
        }
    }
}
#[derive(Default, Copy, Clone, PartialEq, Eq)]
pub(super) enum Sort {
    #[default]
    Growth,
    Release,
    Cpu,
    Pid,
}
impl Sort {
    pub const ALL: [Self; 4] = [Self::Growth, Self::Release, Self::Cpu, Self::Pid];
    pub fn label(self) -> &'static str {
        match self {
            Self::Growth => "Прирост ОЗУ",
            Self::Release => "Убыль ОЗУ",
            Self::Cpu => "Время ЦП",
            Self::Pid => "PID",
        }
    }
}
#[derive(Default)]
pub(super) struct Pair {
    pub a: Option<Capture>,
    pub b: Option<Capture>,
    pub diff: Difference,
    pending: Option<Instant>,
    pub error: Option<String>,
    pub revision: u64,
}
impl Pair {
    pub const TIMEOUT: Duration = Duration::from_secs(20);
    pub fn pending(&self) -> bool {
        self.pending.is_some()
    }
    pub fn request(&mut self, now: Instant) -> bool {
        if self.pending() {
            return false;
        }
        self.error = None;
        self.pending = Some(now);
        true
    }
    pub fn cancel(&mut self) {
        self.pending = None;
    }
    pub fn fail(&mut self, message: &str) {
        if self.pending.take().is_some() {
            self.error = Some(message.into());
        }
    }
    pub fn time_left(&mut self, now: Instant) -> Option<Duration> {
        let remaining = Self::TIMEOUT.saturating_sub(now.saturating_duration_since(self.pending?));
        if remaining.is_zero() {
            self.fail("Сборщик не ответил за 20 секунд. Попробуйте снять ещё раз.");
            None
        } else {
            Some(remaining)
        }
    }
    pub fn accept(
        &mut self,
        at: Instant,
        clock: impl FnOnce() -> String,
        records: Result<&[Record], &str>,
    ) {
        if self.pending.is_none_or(|requested| at < requested) {
            return;
        }
        self.pending = None;
        match records {
            Err(e) => self.error = Some(e.into()),
            Ok(rows) => {
                let capture = Capture::new(rows, at, clock());
                if let Some(a) = &self.a {
                    self.diff = Difference::between(a, &capture);
                    self.b = Some(capture);
                } else {
                    self.a = Some(capture);
                }
                self.error = None;
                self.revision = self.revision.wrapping_add(1);
            }
        }
    }
    pub fn promote(&mut self) {
        if self.pending() {
            return;
        }
        if let Some(b) = self.b.take() {
            self.a = Some(b);
            self.diff = Difference::default();
            self.error = None;
            self.revision = self.revision.wrapping_add(1);
        }
    }
    pub fn clear(&mut self) {
        *self = Self {
            revision: self.revision.wrapping_add(1),
            ..Default::default()
        };
    }
}
