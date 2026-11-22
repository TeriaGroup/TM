//! Physical disk completions and logical process I/O are separate accounts.
//! In particular, cached writes, pipes and network I/O are not disk completions.
use std::time::Duration;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Counts {
    pub read: u64,
    pub write: u64,
    pub reads: u64,
    pub writes: u64,
}
impl Counts {
    pub fn bytes(self) -> u64 {
        self.read.saturating_add(self.write)
    }
    pub fn add(&mut self, b: Self) {
        self.read = self.read.saturating_add(b.read);
        self.write = self.write.saturating_add(b.write);
        self.reads = self.reads.saturating_add(b.reads);
        self.writes = self.writes.saturating_add(b.writes);
    }
    pub fn delta(self, p: Self) -> Option<Self> {
        Some(Self {
            read: self.read.checked_sub(p.read)?,
            write: self.write.checked_sub(p.write)?,
            reads: self.reads.checked_sub(p.reads)?,
            writes: self.writes.checked_sub(p.writes)?,
        })
    }
    pub fn rate(self, dt: Duration) -> Option<Rates> {
        if dt.is_zero() || dt > crate::performance::paging::MAX_RATE_GAP {
            return None;
        }
        let seconds = dt.as_secs_f64();
        Some(Rates {
            read: self.read as f64 / seconds,
            write: self.write as f64 / seconds,
            iops: (self.reads as f64 + self.writes as f64) / seconds,
        })
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rates {
    pub read: f64,
    pub write: f64,
    pub iops: f64,
}
impl Rates {
    pub fn bytes(self) -> f64 {
        self.read + self.write
    }
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum DiskSource {
    System,
    Etw,
    Waiting,
    #[default]
    Unavailable,
}
impl DiskSource {
    pub fn label(self) -> &'static str {
        match self {
            Self::System => "Физические операции диска · системные счётчики Windows",
            Self::Etw => "Физические операции диска · трассировка ETW",
            Self::Waiting => "Для скорости нужны два последовательных замера одного процесса.",
            Self::Unavailable => {
                "Физические счётчики диска недоступны. При отсутствии системных счётчиков используется ETW, если Windows разрешила трассировку."
            }
        }
    }
}
#[derive(Clone, Copy, Debug, Default)]
pub struct Activity {
    pub disk: Option<Rates>,
    pub source: DiskSource,
    pub io: Option<Rates>,
    pub network_trace: bool,
}
#[derive(Clone, Copy, Default)]
pub(super) struct Baseline {
    pub disk: Option<Counts>,
    pub io: Option<Counts>,
}
pub(super) fn interval(
    current: Option<Counts>,
    previous: Option<Counts>,
    dt: Option<Duration>,
) -> Option<(Counts, Rates)> {
    let d = current?.delta(previous?)?;
    Some((d, d.rate(dt?)?))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn read_write_and_iops_are_interval_rates_not_lifetime_counters() {
        let p = Counts {
            read: 100,
            write: 300,
            reads: 1,
            writes: 3,
        };
        let q = Counts {
            read: 1124,
            write: 2348,
            reads: 3,
            writes: 7,
        };
        let dt = Some(Duration::from_secs(2));
        let (d, r) = interval(Some(q), Some(p), dt).unwrap();
        assert_eq!(
            (r.read, r.write, r.iops, d.bytes()),
            (512., 1024., 3., 3072)
        );
        assert_eq!(interval(Some(p), Some(p), dt).unwrap().1, Rates::default());
        assert!(interval(Some(p), Some(q), dt).is_none());
        assert!(interval(Some(q), None, dt).is_none());
        assert!(interval(Some(q), Some(p), Some(Duration::from_secs(60))).is_none());
    }
}
