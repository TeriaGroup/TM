//! Shared contract for process filters, population statistics and A/B observations.
use tm_windows::{details::Record, performance::Unit};
mod category;
pub use category::Dimension;

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
#[serde(untagged)]
pub enum Number {
    Integer(u64),
    Real(f64),
}
impl Number {
    pub fn value(self) -> f64 {
        match self {
            Self::Integer(n) => n as f64,
            Self::Real(n) => n,
        }
    }
    pub fn raw(self) -> String {
        match self {
            Self::Integer(n) => n.to_string(),
            Self::Real(n) => n.to_string(),
        }
    }
    pub fn compare(self, other: Self) -> std::cmp::Ordering {
        match (self, other) {
            (Self::Integer(a), Self::Integer(b)) => a.cmp(&b),
            _ => self.value().total_cmp(&other.value()),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scale {
    Count,
    Percent,
    Bytes,
    Rate,
    Ops,
    Time,
    Seconds,
    BytesPerOp,
}
impl Scale {
    pub fn unit(self) -> &'static str {
        match self {
            Self::Count => "шт.",
            Self::Percent => "%",
            Self::Bytes => "Б",
            Self::Rate => "Б/с",
            Self::Ops => "оп/с",
            Self::Time => "100 нс",
            Self::Seconds => "с",
            Self::BytesPerOp => "Б/оп",
        }
    }
    pub fn format(self, n: f64) -> String {
        match self {
            Self::Bytes => Unit::Bytes.format(Some(n)),
            Self::BytesPerOp => format!("{}/оп", Unit::Bytes.format(Some(n))),
            Self::Rate => Unit::BytesPerSecond.format(Some(n)),
            Self::Time => format!("{:.3} с", n / 1e7).replace('.', ","),
            Self::Count if n.fract() == 0. => format!("{n:.0}"),
            _ => format!("{n:.2} {}", self.unit()).replace('.', ","),
        }
    }
    pub fn parse(self, s: &str) -> Option<Number> {
        let end = s
            .find(|c: char| !c.is_ascii_digit() && !matches!(c, '.' | ','))
            .unwrap_or(s.len());
        let n = s[..end].replace(',', ".").parse::<f64>().ok()?;
        let unit = &s[end..];
        let multiplier: f64 = match self {
            Self::Count if matches!(unit, "" | "шт" | "шт.") => 1.,
            Self::Percent if matches!(unit, "" | "%") => 1.,
            Self::Ops if matches!(unit, "" | "iops" | "оп/с") => 1.,
            Self::Time | Self::Seconds => {
                let seconds = match unit {
                    "" | "s" | "с" => 1.,
                    "ms" | "мс" => 0.001,
                    "min" | "мин" => 60.,
                    "h" | "ч" => 3600.,
                    _ => return None,
                };
                if self == Self::Time {
                    seconds * 1e7
                } else {
                    seconds
                }
            }
            Self::Bytes | Self::Rate | Self::BytesPerOp => {
                let u = if self == Self::Rate && !unit.is_empty() {
                    unit.strip_suffix("/s")
                        .or_else(|| unit.strip_suffix("/с"))?
                } else if self == Self::BytesPerOp {
                    unit.strip_suffix("/op")
                        .or_else(|| unit.strip_suffix("/оп"))
                        .unwrap_or(unit)
                } else {
                    unit
                };
                if u.is_empty() && !unit.is_empty() {
                    return None;
                }
                match u {
                    "" if self == Self::BytesPerOp => 1.,
                    "" => 1048576.,
                    "b" | "б" => 1.,
                    "kib" | "киб" => 1024.,
                    "mib" | "миб" => 1048576.,
                    "gib" | "гиб" => 1073741824.,
                    "tib" | "тиб" => 1099511627776.,
                    "kb" | "кб" => 1e3,
                    "mb" | "мб" => 1e6,
                    "gb" | "гб" => 1e9,
                    "tb" | "тб" => 1e12,
                    _ => return None,
                }
            }
            _ => return None,
        };
        // Retain integer thresholds above f64's exact range (e.g. lifetime byte counters).
        if multiplier >= 1.
            && multiplier.fract() == 0.
            && let Ok(whole) = s[..end].parse::<u64>()
        {
            return whole.checked_mul(multiplier as u64).map(Number::Integer);
        }
        let v = n * multiplier;
        (v.is_finite() && v >= 0.).then_some(Number::Real(v))
    }
}
#[cfg(test)]
mod tests;
fn i(v: Option<u64>) -> Option<Number> {
    v.map(Number::Integer)
}
fn f(v: Option<f64>) -> Option<Number> {
    v.filter(|n| n.is_finite() && *n >= 0.)
        .map(|n| Number::Real(if n == 0. { 0. } else { n }))
}
fn ratio(n: Option<f64>, d: Option<f64>, scale: f64) -> Option<Number> {
    f(n.zip(d).and_then(|(a, b)| (b > 0.).then(|| a / b * scale)))
}
macro_rules! catalogue {
    ($r:ident; $($variant:ident, $key:literal, $label:literal, $scale:ident, $cumulative:literal, $value:expr;)+) => {
        #[derive(Clone,Copy,Debug,Eq,PartialEq,Hash)]
        #[repr(usize)]
        pub enum Metric { $($variant,)+ }
        impl Metric {
            pub const ALL:&'static [Self]=&[$(Self::$variant,)+];
            pub fn key(self)->&'static str {match self {$(Self::$variant=>$key,)+}}
            pub fn title(self)->&'static str {match self {$(Self::$variant=>$label,)+}}
            pub fn scale(self)->Scale {match self {$(Self::$variant=>Scale::$scale,)+}}
            pub fn cumulative(self)->bool {match self {$(Self::$variant=>$cumulative,)+}}
            pub fn find(key:&str)->Option<Self> {match key {$($key=>Some(Self::$variant),)+ _=>None}}
            pub fn read(self,$r:&Record)->Option<Number> {match self {$(Self::$variant=>$value,)+}}
        }
    }
}
catalogue! {r;
    Cpu,"cpu","Загрузка ЦП",Percent,false,f(r.cpu);
    Ram,"ram","Частная ОЗУ",Bytes,false,i(r.memory);
    Gpu,"gpu","Загрузка GPU",Percent,false,f(r.graphics.gpu.percent.map(f64::from));
    Disk,"disk","Физический обмен с диском",Rate,false,f(r.disk_bps);
    Net,"net","Сетевой трафик",Rate,false,f(r.network_bps);
    Threads,"threads","Потоки",Count,false,i(Some(r.threads.into()));
    Handles,"handles","Дескрипторы",Count,false,i(r.handles.map(u64::from));
    Working,"ws","Полный рабочий набор",Bytes,false,i(r.extra.working_set);
    Commit,"commit","Частная выделенная память",Bytes,false,i(r.extra.private_commit());
    Vram,"vram","Выделенная память GPU",Bytes,false,i(r.graphics.gpu.dedicated);
    Shared,"sharedgpu","Общая память GPU",Bytes,false,i(r.graphics.gpu.shared);
    TotalGpu,"gpumem","Учтённая память GPU, всего",Bytes,false,i(r.graphics.gpu.dedicated.zip(r.graphics.gpu.shared).and_then(|(a,b)|a.checked_add(b)));
    Npu,"npu","Загрузка NPU",Percent,false,f(r.graphics.npu.percent.map(f64::from));
    DiskRead,"diskread","Физическое чтение",Rate,false,f(r.activity.disk.map(|v|v.read));
    DiskWrite,"diskwrite","Физическая запись",Rate,false,f(r.activity.disk.map(|v|v.write));
    Iops,"iops","Физические операции диска",Ops,false,f(r.activity.disk.map(|v|v.iops));
    IoRead,"ioread","Логическое чтение",Rate,false,f(r.activity.io.map(|v|v.read));
    IoWrite,"iowrite","Логическая запись",Rate,false,f(r.activity.io.map(|v|v.write));
    IoOps,"ioops","Логические операции ввода-вывода",Ops,false,f(r.activity.io.map(|v|v.iops));
    CpuTime,"cputime","Накопленное время ЦП",Time,true,i(r.cpu_ticks);
    BasePriority,"basepriority","Базовый приоритет",Count,false,i(r.extra.counter(19));
    Gdi,"gdi","Объекты GDI",Count,false,i(r.extra.counter(2));
    UserObjects,"userobjects","Объекты USER",Count,false,i(r.extra.counter(3));
    PeakWs,"peakws","Пиковый рабочий набор",Bytes,true,i(r.extra.counter(4));
    PeakCommit,"peakcommit","Пик выделенной памяти",Bytes,true,i(r.extra.counter(7));
    Faults,"faults","Ошибки страниц",Count,true,i(r.extra.counter(8));
    Paged,"paged","Выгружаемый пул",Bytes,false,i(r.extra.counter(9));
    Nonpaged,"nonpaged","Невыгружаемый пул",Bytes,false,i(r.extra.counter(10));
    Kernel,"kernel","Время в ядре",Time,true,i(r.extra.counter(11));
    UserTime,"usertime","Время пользователя",Time,true,i(r.extra.counter(12));
    Reads,"reads","Операции чтения за жизнь",Count,true,i(r.extra.counter(13));
    Writes,"writes","Операции записи за жизнь",Count,true,i(r.extra.counter(14));
    OtherOps,"otherops","Прочие операции за жизнь",Count,true,i(r.extra.counter(15));
    ReadBytes,"readbytes","Байты чтения за жизнь",Bytes,true,i(r.extra.counter(16));
    WriteBytes,"writebytes","Байты записи за жизнь",Bytes,true,i(r.extra.counter(17));
    OtherBytes,"otherbytes","Байты прочих операций за жизнь",Bytes,true,i(r.extra.counter(18));
    DiskDelta,"diskdelta","Байты диска за интервал",Bytes,false,i(r.disk_delta);
    Interval,"interval","Фактический интервал замера",Seconds,false,f(r.sample_seconds);
    AvgDisk,"diskrequest","Средний размер физической операции",BytesPerOp,false,ratio(r.activity.disk.map(|d|d.bytes()),r.activity.disk.map(|d|d.iops),1.);
    AvgIo,"iorequest","Средний размер логической операции",BytesPerOp,false,ratio(r.activity.io.map(|d|d.bytes()),r.activity.io.map(|d|d.iops),1.);
    PrivateShare,"privatepct","Частная доля рабочего набора",Percent,false,ratio(r.memory.map(|n|n as f64),r.extra.working_set.map(|n|n as f64),100.);
    Nonprivate,"nonprivate","Нечастная часть рабочего набора",Bytes,false,i(r.extra.working_set.zip(r.memory).and_then(|(w,m)|w.checked_sub(m)));
    PeakGap,"wsgap","Расстояние до пика рабочего набора",Bytes,false,i(r.extra.counter(4).zip(r.extra.working_set).and_then(|(p,w)|p.checked_sub(w)));
    CommitGap,"commitgap","Расстояние до пика commit",Bytes,false,i(r.extra.counter(7).zip(r.extra.private_commit()).and_then(|(p,c)|p.checked_sub(c)));
    KernelPart,"kernelpct","Доля времени ЦП в ядре",Percent,false,ratio(r.extra.counter(11).map(|v|v as f64),r.cpu_ticks.map(|v|v as f64),100.);
    DiskWritePart,"diskwritepct","Доля записи в дисковом потоке",Percent,false,ratio(r.activity.disk.map(|d|d.write),r.activity.disk.map(|d|d.bytes()),100.);
    IoWritePart,"iowritepct","Доля записи в логическом I/O",Percent,false,ratio(r.activity.io.map(|d|d.write),r.activity.io.map(|d|d.bytes()),100.);
    HandlesThread,"handlesperthread","Дескрипторы на поток",Count,false,ratio(r.handles.map(f64::from),Some(r.threads.into()),1.);
    RamThread,"ramperthread","Частная ОЗУ на поток",Bytes,false,ratio(r.memory.map(|v|v as f64),Some(r.threads.into()),1.);
    SharedPart,"sharedgpupct","Доля общей памяти в памяти GPU",Percent,false,ratio(r.graphics.gpu.shared.map(|v|v as f64),r.graphics.gpu.shared.zip(r.graphics.gpu.dedicated).map(|(a,b)|a as f64+b as f64),100.);
}
