use super::{Series, Unit, memory::Dimm};
use std::{collections::BTreeMap, sync::Arc, time::Instant};

#[derive(Clone, Debug)]
pub struct Sensor {
    pub series: Series,
    pub source: &'static str,
}
#[derive(Clone, Debug)]
pub struct MemoryReading {
    pub sampled_ms: u64,
    pub sensors: Vec<Sensor>,
}
/// Device-reported temperature instance. Zero is the drive-level reading;
/// positive indices identify individual sensors and are never renumbered.
pub type DiskTemperatures = BTreeMap<u16, DiskTemperature>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DiskTemperature {
    pub celsius: i16,
    pub source: &'static str,
}
#[derive(Clone, Debug)]
pub struct Smart {
    pub source: &'static str,
    pub sampled: Instant,
    pub warning: Option<bool>,
    pub temperatures: DiskTemperatures,
    pub values: Vec<(String, String)>,
    pub attributes: Vec<AtaAttribute>,
}
#[derive(Clone, Debug)]
pub struct AtaAttribute {
    pub id: u8,
    pub current: u8,
    pub worst: u8,
    pub raw: u64,
}
#[derive(Clone, Debug, Default)]
pub struct Diagnostics {
    pub disk_latency_ms: Option<f64>,
    pub profile: Arc<Vec<Fact>>,
    pub(super) pci: Option<[u32; 3]>,
    pub(super) pnp: Option<String>,
    pub(super) vendor: Option<u32>,
    pub(super) linked_gpu: bool,
    pub(super) integrated_gpu: Option<bool>,
    pub sensors: Vec<Sensor>,
    pub modules: Arc<[Dimm]>,
    /// Largest individual data/unified cache, not the sum over CCDs or sockets.
    pub largest_data_cache: Option<usize>,
    pub undescribed_slots: usize,
    pub spd: Arc<[super::memory::spd::Module]>,
    pub collector: &'static str,
    pub gpu_thermal_note: &'static str,
    pub(super) die_probe: Option<super::hotspot::DieSample>,
    pub spd_state: &'static str,
    pub memory_live_until: Option<Instant>,
    pub controller_live_until: Option<Instant>,
    pub last_memory: Option<MemoryReading>,
    pub firmware_at_ms: Option<u64>,
    pub smart: Option<Arc<Smart>>,
    pub smart_note: Option<&'static str>,
    pub disk_temperatures: DiskTemperatures,
}
/// Inventory, not a time series. In particular a bandwidth limit is not a measured rate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fact {
    pub group: &'static str,
    pub label: String,
    pub value: String,
    pub source: &'static str,
}
pub(super) fn fact(
    facts: &mut Vec<Fact>,
    group: &'static str,
    label: impl Into<String>,
    value: impl ToString,
    source: &'static str,
) {
    let value = value.to_string();
    let value = value.trim();
    if value.is_empty()
        || [
            "unknown",
            "none",
            "n/a",
            "not specified",
            "default string",
            "to be filled by o.e.m.",
        ]
        .iter()
        .any(|s| value.eq_ignore_ascii_case(s))
    {
        return;
    }
    facts.push(Fact {
        group,
        label: label.into(),
        value: value.into(),
        source,
    });
}
impl Diagnostics {
    /// Sources are offered in priority order. Never overwrite a measured zero with a fallback.
    pub(super) fn sensor(
        &mut self,
        key: &str,
        label: &str,
        unit: Unit,
        v: f64,
        source: &'static str,
    ) {
        let valid = match unit {
            Unit::Percent => (0.0..=100.).contains(&v),
            Unit::Celsius => (-80.0..=200.).contains(&v),
            Unit::Watts => (0.0..=4000.).contains(&v),
            Unit::Volts if key.starts_with("gpu-") => (0.0..=4.).contains(&v),
            Unit::Volts => (0.0..=60.).contains(&v),
            Unit::Amps => (0.0..=1000.).contains(&v),
            Unit::Mhz => (0.0..=20000.).contains(&v),
            Unit::Rpm => (0.0..=50000.).contains(&v),
            Unit::Cycles if key.ends_with("-tREFI") => (1.0..=65535.).contains(&v),
            Unit::Cycles => (0.5..=10000.).contains(&v),
            _ => false,
        };
        if valid && self.get(key).is_none() {
            self.sensors.push(Sensor {
                series: Series::new(key, label, unit, Some(v), None),
                source,
            });
        }
    }
    pub fn get(&self, key: &str) -> Option<&Sensor> {
        self.sensors.iter().find(|s| s.series.key == key)
    }
    pub fn known_integrated_gpu(&self) -> bool {
        self.integrated_gpu == Some(true) && !self.linked_gpu
    }
    /// Whole external inputs only: a pin, PCIe slot or core voltage is not a connector reading.
    pub(super) fn connector_inputs(&self) -> impl Iterator<Item = &Sensor> {
        self.sensors
            .iter()
            .filter(|s| s.series.unit == Unit::Volts && s.series.key.starts_with("rail-input-"))
    }
}
