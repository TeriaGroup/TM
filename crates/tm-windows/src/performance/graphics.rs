//! Per-process WDDM measurements from one collection. Physical engines run in
//! parallel: only contributions to the *same* engine may be added across PIDs.
use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
};
use tm_core::ProcessKey;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Hash)]
pub enum Slot {
    Gpu(u32),
    Npu(u32),
}
impl std::fmt::Display for Slot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Gpu(i) => write!(f, "GPU {i}"),
            Self::Npu(i) => write!(f, "NPU {i}"),
        }
    }
}
#[derive(Debug)]
pub struct DeviceInfo {
    pub slot: Slot,
    pub model: String,
    pub dedicated_capacity: Option<u64>,
    pub shared_capacity: Option<u64>,
}
#[derive(Clone, Debug)]
pub struct Engine {
    pub name: Arc<str>,
    pub percent: f32,
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum MemorySource {
    #[default]
    Missing,
    Driver,
    Counter,
    Mixed,
}
impl MemorySource {
    pub fn joined(self, b: Self) -> Self {
        match (self, b) {
            (Self::Missing, v) | (v, Self::Missing) => v,
            (a, b) if a == b => a,
            _ => Self::Mixed,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Driver => "WDDM · локальная память процесса",
            Self::Counter => "PDH · учёт видеопамяти Windows",
            Self::Mixed => "WDDM и PDH (разные процессы)",
            Self::Missing => "Нет подтверждённого значения",
        }
    }
}
#[derive(Clone, Debug)]
pub struct DeviceUsage {
    pub memory_source: MemorySource,
    pub pdh_dedicated: Option<u64>,
    pub info: Arc<DeviceInfo>,
    pub engines: BTreeMap<(u32, u32), Engine>,
    pub dedicated: Option<u64>,
    pub shared: Option<u64>,
    pub corrected: bool,
    pub rejected: bool,
}
impl DeviceUsage {
    pub fn busiest(&self) -> Option<(&(u32, u32), &Engine)> {
        self.engines
            .iter()
            .max_by(|(a, x), (b, y)| x.percent.total_cmp(&y.percent).then_with(|| b.cmp(a)))
    }
    pub(super) fn add_engine(&mut self, id: (u32, u32), name: &str, percent: f32) {
        self.engines
            .entry(id)
            .and_modify(|e| e.percent = (e.percent + percent).min(100.))
            .or_insert_with(|| Engine {
                name: name.into(),
                percent: percent.clamp(0., 100.),
            });
    }
}
#[derive(Clone, Default, Debug)]
pub struct Summary {
    pub percent: Option<f32>,
    pub engine: Option<String>,
    pub dedicated: Option<u64>,
    pub shared: Option<u64>,
    /// Incomplete accounting for engine time, dedicated memory and shared memory respectively.
    pub partial: [bool; 3],
    pub reporting_processes: [usize; 3],
}
impl Summary {
    fn gaps(&self) -> [bool; 3] {
        let absent = [
            self.percent.is_none(),
            self.dedicated.is_none(),
            self.shared.is_none(),
        ];
        std::array::from_fn(|i| absent[i] || self.partial[i])
    }
}
pub(super) fn sum(acc: &mut Option<u64>, n: Option<u64>) {
    if let Some(n) = n {
        *acc = Some(acc.unwrap_or(0).saturating_add(n));
    }
}
#[derive(Clone, Default, Debug)]
pub struct ProcessAccelerators {
    pub devices: BTreeMap<Slot, DeviceUsage>,
    pub gpu: Summary,
    pub npu: Summary,
}
impl ProcessAccelerators {
    pub fn from_devices(devices: impl IntoIterator<Item = DeviceUsage>) -> Self {
        let mut row = Self {
            devices: devices.into_iter().map(|d| (d.info.slot, d)).collect(),
            ..Self::default()
        };
        row.summarize();
        row
    }
    pub(super) fn device(&mut self, info: &Arc<DeviceInfo>) -> &mut DeviceUsage {
        self.devices
            .entry(info.slot)
            .or_insert_with(|| DeviceUsage {
                memory_source: MemorySource::Missing,
                pdh_dedicated: None,
                info: Arc::clone(info),
                engines: BTreeMap::new(),
                dedicated: None,
                shared: None,
                corrected: false,
                rejected: false,
            })
    }
    pub(super) fn summarize(&mut self) {
        self.gpu = Summary::default();
        self.npu = Summary::default();
        for (&slot, d) in &self.devices {
            let s = if matches!(slot, Slot::Gpu(_)) {
                &mut self.gpu
            } else {
                &mut self.npu
            };
            if let Some((_, e)) = d.busiest()
                && s.percent.is_none_or(|old| e.percent > old)
            {
                s.percent = Some(e.percent);
                s.engine = (e.percent > 0.).then(|| format!("{slot} · {}", e.name));
            }
            s.partial[0] |= d.engines.is_empty();
            s.partial[1] |= d.dedicated.is_none() || d.rejected;
            s.partial[2] |= d.shared.is_none();
            sum(&mut s.dedicated, d.dedicated);
            sum(&mut s.shared, d.shared);
        }
        for s in [&mut self.gpu, &mut self.npu] {
            s.reporting_processes = [
                s.percent.is_some(),
                s.dedicated.is_some(),
                s.shared.is_some(),
            ]
            .map(usize::from);
        }
    }
    pub fn combined<'a>(members: impl IntoIterator<Item = &'a Self>) -> Self {
        let mut out = Self::default();
        let mut gaps = [[false; 3]; 2];
        let mut reports = [[0; 3]; 2];
        for member in members {
            for ((acc, n), s) in gaps
                .iter_mut()
                .zip(&mut reports)
                .zip([&member.gpu, &member.npu])
            {
                for (bit, missing) in acc.iter_mut().zip(s.gaps()) {
                    *bit |= missing;
                }
                for (count, v) in n.iter_mut().zip(s.reporting_processes) {
                    *count += v;
                }
            }
            for d in member.devices.values() {
                let dest = out.device(&d.info);
                dest.memory_source = dest.memory_source.joined(d.memory_source);
                sum(&mut dest.pdh_dedicated, d.pdh_dedicated);
                sum(&mut dest.dedicated, d.dedicated);
                sum(&mut dest.shared, d.shared);
                dest.corrected |= d.corrected;
                dest.rejected |= d.rejected;
                for (&id, e) in &d.engines {
                    dest.add_engine(id, &e.name, e.percent);
                }
            }
        }
        out.summarize();
        for ((s, gaps), reports) in [&mut out.gpu, &mut out.npu]
            .into_iter()
            .zip(gaps)
            .zip(reports)
        {
            for (x, gap) in s.partial.iter_mut().zip(gaps) {
                *x |= gap;
            }
            s.reporting_processes = reports;
        }
        out
    }
}

#[derive(Clone, Default, Debug)]
pub struct Sample {
    pub(super) cutoff: u64,
    pub(super) rows: HashMap<u32, Arc<ProcessAccelerators>>,
}
impl Sample {
    pub fn process(&self, key: ProcessKey) -> Option<&Arc<ProcessAccelerators>> {
        // PDH instance names only identify a PID. A brand new instance must not
        // inherit the previous owner's utilization interval.
        key.created_at.filter(|t| *t > 0 && *t < self.cutoff)?;
        self.rows.get(&key.pid)
    }
}
