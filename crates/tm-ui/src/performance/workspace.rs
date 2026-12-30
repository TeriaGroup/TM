use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};
use tm_windows::performance::{Kind, Resource, Series, Snapshot, Unit};

pub const DASHBOARD_KEY: &str = "dashboard";
pub(super) const DISK_TEMP_KEY: &str = "disk-temp-0";
pub(super) const ACTIVATE_AFTER: Duration = Duration::from_secs(4);
pub(super) const DEACTIVATE_AFTER: Duration = Duration::from_secs(120);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ExperienceMode {
    Basic,
    #[default]
    Expert,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum DashboardPreset {
    #[default]
    Basic,
    GamingLoad,
    Sensors,
    Custom,
}

impl DashboardPreset {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Basic => "Базовый",
            Self::GamingLoad => "Игры / Нагрузка",
            Self::Sensors => "Датчики / Эксперт",
            Self::Custom => "Свой набор",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum TileStyle {
    #[default]
    Chart,
    Compact,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MetricRef {
    pub resource_key: String,
    pub metric_key: String,
    #[serde(default)]
    pub fallback_label: String,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DashboardTile {
    pub metric: MetricRef,
    #[serde(default)]
    pub style: TileStyle,
    #[serde(default)]
    pub wide: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct PerformanceWorkspace {
    pub mode: ExperienceMode,
    pub preset: DashboardPreset,
    pub tiles: Vec<DashboardTile>,
    pub pinned_overview: BTreeMap<String, Vec<String>>,
    pub pinned_devices: Vec<String>,
    pub hidden_devices: Vec<String>,
    #[serde(default = "default_true")]
    pub hide_inactive_devices: bool,
    #[serde(default = "default_true")]
    pub prefer_dashboard: bool,
}

impl Default for PerformanceWorkspace {
    fn default() -> Self {
        Self {
            mode: ExperienceMode::Expert,
            preset: DashboardPreset::Basic,
            tiles: Vec::new(),
            pinned_overview: BTreeMap::new(),
            pinned_devices: Vec::new(),
            hidden_devices: Vec::new(),
            hide_inactive_devices: true,
            prefer_dashboard: true,
        }
    }
}

impl PerformanceWorkspace {
    pub(super) fn active_tiles(&self, s: &Snapshot) -> Vec<DashboardTile> {
        if self.preset == DashboardPreset::Custom {
            self.tiles.clone()
        } else {
            preset_tiles(self.preset, s)
        }
    }

    pub(super) fn materialize_custom(&mut self, s: &Snapshot) {
        if self.preset != DashboardPreset::Custom {
            self.tiles = preset_tiles(self.preset, s);
            self.preset = DashboardPreset::Custom;
        }
    }

    pub(super) fn has_dashboard_metric(
        &self,
        s: &Snapshot,
        resource_key: &str,
        metric_key: &str,
    ) -> bool {
        let tiles = self.active_tiles(s);
        tiles
            .iter()
            .any(|t| t.metric.resource_key == resource_key && t.metric.metric_key == metric_key)
    }

    pub(super) fn toggle_dashboard_metric(
        &mut self,
        s: &Snapshot,
        resource_key: &str,
        metric_key: &str,
        fallback_label: &str,
        style: TileStyle,
    ) {
        self.materialize_custom(s);
        if let Some(idx) = self.tiles.iter().position(|t| {
            t.metric.resource_key == resource_key && t.metric.metric_key == metric_key
        }) {
            self.tiles.remove(idx);
        } else {
            self.tiles.push(DashboardTile {
                metric: MetricRef {
                    resource_key: resource_key.to_owned(),
                    metric_key: metric_key.to_owned(),
                    fallback_label: fallback_label.to_owned(),
                },
                style,
                wide: false,
            });
        }
    }

    pub(super) fn has_overview_pin(&self, resource_key: &str, metric_key: &str) -> bool {
        self.pinned_overview
            .get(resource_key)
            .is_some_and(|list| list.iter().any(|k| k == metric_key))
    }

    pub(super) fn toggle_overview_pin(&mut self, resource_key: &str, metric_key: &str) {
        let entry = self
            .pinned_overview
            .entry(resource_key.to_owned())
            .or_default();
        if let Some(idx) = entry.iter().position(|k| k == metric_key) {
            entry.remove(idx);
            if entry.is_empty() {
                self.pinned_overview.remove(resource_key);
            }
        } else {
            entry.push(metric_key.to_owned());
        }
    }

    pub(super) fn is_device_pinned(&self, key: &str) -> bool {
        self.pinned_devices.iter().any(|k| k == key)
    }

    pub(super) fn is_device_hidden(&self, key: &str) -> bool {
        self.hidden_devices.iter().any(|k| k == key)
    }

    pub(super) fn toggle_device_pin(&mut self, key: &str) {
        if let Some(idx) = self.pinned_devices.iter().position(|k| k == key) {
            self.pinned_devices.remove(idx);
        } else {
            self.hidden_devices.retain(|k| k != key);
            self.pinned_devices.push(key.to_owned());
        }
    }

    pub(super) fn toggle_device_hidden(&mut self, key: &str) {
        if let Some(idx) = self.hidden_devices.iter().position(|k| k == key) {
            self.hidden_devices.remove(idx);
        } else {
            self.pinned_devices.retain(|k| k != key);
            self.hidden_devices.push(key.to_owned());
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct ResolvedMetric {
    pub resource_key: String,
    pub resource_title: String,
    pub kind: Kind,
    pub series: Series,
    pub source: Option<&'static str>,
    #[allow(dead_code)]
    pub is_sensor: bool,
}

fn disk_temp_series(r: &Resource) -> Option<(Series, &'static str)> {
    if r.kind != Kind::Disk {
        return None;
    }
    let t = r.diagnostics.disk_temperatures.get(&0)?;
    Some((
        Series::new(
            DISK_TEMP_KEY,
            "Температура диска",
            Unit::Celsius,
            Some(f64::from(t.celsius)),
            None,
        ),
        t.source,
    ))
}

pub(super) fn catalog_metrics(s: &Snapshot) -> Vec<ResolvedMetric> {
    let mut out = Vec::new();
    for r in &s.resources {
        let has_busy = r.series.iter().any(|m| m.key == "busy");
        for m in &r.series {
            if m.key.starts_with("core-")
                || m.key.starts_with("node-")
                || m.key.starts_with("pf-")
                || (has_busy && m.key.starts_with("engine-"))
            {
                continue;
            }
            out.push(ResolvedMetric {
                resource_key: r.key.clone(),
                resource_title: r.title.clone(),
                kind: r.kind,
                series: m.clone(),
                source: None,
                is_sensor: false,
            });
        }
        for sensor in &r.diagnostics.sensors {
            out.push(ResolvedMetric {
                resource_key: r.key.clone(),
                resource_title: r.title.clone(),
                kind: r.kind,
                series: sensor.series.clone(),
                source: Some(sensor.source),
                is_sensor: true,
            });
        }
        if let Some((series, source)) = disk_temp_series(r) {
            out.push(ResolvedMetric {
                resource_key: r.key.clone(),
                resource_title: r.title.clone(),
                kind: r.kind,
                series,
                source: Some(source),
                is_sensor: true,
            });
        }
    }
    out
}

pub(super) fn resolve_metric(s: &Snapshot, target: &MetricRef) -> Option<ResolvedMetric> {
    let r = s.resources.iter().find(|r| r.key == target.resource_key)?;
    if let Some(m) = r.series.iter().find(|m| m.key == target.metric_key) {
        return Some(ResolvedMetric {
            resource_key: r.key.clone(),
            resource_title: r.title.clone(),
            kind: r.kind,
            series: m.clone(),
            source: None,
            is_sensor: false,
        });
    }
    if let Some(sensor) = r
        .diagnostics
        .sensors
        .iter()
        .find(|s| s.series.key == target.metric_key)
    {
        return Some(ResolvedMetric {
            resource_key: r.key.clone(),
            resource_title: r.title.clone(),
            kind: r.kind,
            series: sensor.series.clone(),
            source: Some(sensor.source),
            is_sensor: true,
        });
    }
    if target.metric_key == DISK_TEMP_KEY
        && let Some((series, source)) = disk_temp_series(r)
    {
        return Some(ResolvedMetric {
            resource_key: r.key.clone(),
            resource_title: r.title.clone(),
            kind: r.kind,
            series,
            source: Some(source),
            is_sensor: true,
        });
    }
    None
}

fn push_tile(
    out: &mut Vec<DashboardTile>,
    resource_key: &str,
    metric_key: &str,
    fallback_label: &str,
    style: TileStyle,
) {
    if out
        .iter()
        .any(|t| t.metric.resource_key == resource_key && t.metric.metric_key == metric_key)
    {
        return;
    }
    out.push(DashboardTile {
        metric: MetricRef {
            resource_key: resource_key.to_owned(),
            metric_key: metric_key.to_owned(),
            fallback_label: fallback_label.to_owned(),
        },
        style,
        wide: false,
    });
}

fn detail<'a>(r: &'a Resource, label: &str) -> Option<&'a str> {
    r.details
        .iter()
        .find(|(k, _)| k == label)
        .map(|(_, v)| v.as_str())
}

fn primary_gpu(s: &Snapshot) -> Option<&Resource> {
    s.resources
        .iter()
        .find(|r| r.kind == Kind::Gpu && !r.diagnostics.known_integrated_gpu())
        .or_else(|| s.resources.iter().find(|r| r.kind == Kind::Gpu))
}

fn primary_network(s: &Snapshot) -> Option<&Resource> {
    s.resources
        .iter()
        .find(|r| {
            r.kind == Kind::Network
                && detail(r, "Состояние") != Some("Отключено")
                && !is_virtual_network_name(r)
        })
        .or_else(|| {
            s.resources
                .iter()
                .find(|r| r.kind == Kind::Network && detail(r, "Состояние") != Some("Отключено"))
        })
}

fn find_cpu_temp(cpu: &Resource) -> Option<(&str, &str)> {
    for key in ["cpu-0-temp", "cpu-0-tdie"] {
        if let Some(sensor) = cpu.diagnostics.get(key) {
            return Some((sensor.series.key.as_str(), sensor.series.label.as_str()));
        }
    }
    cpu.diagnostics
        .sensors
        .iter()
        .find(|s| {
            s.series.unit == Unit::Celsius
                && s.series.key.starts_with("cpu-")
                && (s.series.key.ends_with("-temp") || s.series.key.ends_with("-tdie"))
        })
        .map(|s| (s.series.key.as_str(), s.series.label.as_str()))
}

fn find_gpu_power(gpu: &Resource) -> Option<(&str, &str)> {
    for key in [
        "gpu-power",
        "gpu-gfx-power",
        "gpu-chip-power",
        "gpu-reported-watts",
    ] {
        if let Some(sensor) = gpu.diagnostics.get(key) {
            return Some((sensor.series.key.as_str(), sensor.series.label.as_str()));
        }
    }
    None
}

fn primary_disk(s: &Snapshot) -> Option<&Resource> {
    s.resources
        .iter()
        .find(|r| {
            r.kind == Kind::Disk
                && (detail(r, "Системный диск") == Some("Да") || r.title.contains("C:"))
        })
        .or_else(|| {
            s.resources
                .iter()
                .find(|r| r.kind == Kind::Disk && !is_dormant_candidate(r))
        })
        .or_else(|| s.resources.iter().find(|r| r.kind == Kind::Disk))
}

pub(super) fn preset_tiles(preset: DashboardPreset, s: &Snapshot) -> Vec<DashboardTile> {
    let mut out = Vec::new();
    let cpu = s.resources.iter().find(|r| r.kind == Kind::Cpu);
    let ram = s.resources.iter().find(|r| r.kind == Kind::Memory);
    let gpu = primary_gpu(s);
    let disk = primary_disk(s);
    let net = primary_network(s);
    let battery = s.resources.iter().find(|r| r.kind == Kind::Battery);

    match preset {
        DashboardPreset::Basic => {
            // Balanced Charts: CPU %, Memory, Primary GPU %, Primary Disk (or Network)
            if let Some(cpu) = cpu {
                push_tile(
                    &mut out,
                    &cpu.key,
                    "total",
                    "Использование",
                    TileStyle::Chart,
                );
            }
            if let Some(ram) = ram
                && let Some(first) = ram.series.first()
            {
                push_tile(
                    &mut out,
                    &ram.key,
                    &first.key,
                    &first.label,
                    TileStyle::Chart,
                );
            }
            if let Some(gpu) = gpu
                && let Some(busy) = gpu
                    .series
                    .iter()
                    .find(|m| m.key == "busy")
                    .or(gpu.series.first())
            {
                push_tile(&mut out, &gpu.key, &busy.key, &busy.label, TileStyle::Chart);
            }
            let mut net_as_chart = false;
            if let Some(disk) = disk
                && let Some(first) = disk.series.first()
            {
                push_tile(
                    &mut out,
                    &disk.key,
                    &first.key,
                    &first.label,
                    TileStyle::Chart,
                );
            } else if let Some(net) = net {
                let metric = net
                    .series
                    .iter()
                    .find(|m| m.key == "receive")
                    .or_else(|| net.series.iter().find(|m| m.key == "send"))
                    .or(net.series.first());
                if let Some(m) = metric {
                    push_tile(&mut out, &net.key, &m.key, &m.label, TileStyle::Chart);
                    net_as_chart = true;
                }
            }

            // Compact KPI Strip: temps, power, disk temp, network, battery
            if let Some(cpu) = cpu {
                if let Some((k, label)) = find_cpu_temp(cpu) {
                    push_tile(&mut out, &cpu.key, k, label, TileStyle::Compact);
                }
                if let Some(power) = cpu.diagnostics.get("cpu-0-power") {
                    push_tile(
                        &mut out,
                        &cpu.key,
                        &power.series.key,
                        &power.series.label,
                        TileStyle::Compact,
                    );
                }
            }
            if let Some(gpu) = gpu {
                if let Some(temp) = gpu.diagnostics.get("gpu-temp") {
                    push_tile(
                        &mut out,
                        &gpu.key,
                        &temp.series.key,
                        &temp.series.label,
                        TileStyle::Compact,
                    );
                }
                if let Some((k, label)) = find_gpu_power(gpu) {
                    push_tile(&mut out, &gpu.key, k, label, TileStyle::Compact);
                }
            }
            if let Some(disk) = disk
                && disk.diagnostics.disk_temperatures.contains_key(&0)
            {
                push_tile(
                    &mut out,
                    &disk.key,
                    DISK_TEMP_KEY,
                    "Температура диска",
                    TileStyle::Compact,
                );
            }
            if !net_as_chart && let Some(net) = net {
                let metric = net
                    .series
                    .iter()
                    .find(|m| m.key == "receive")
                    .or_else(|| net.series.iter().find(|m| m.key == "send"))
                    .or(net.series.first());
                if let Some(m) = metric {
                    push_tile(&mut out, &net.key, &m.key, &m.label, TileStyle::Compact);
                }
            }
            if let Some(bat) = battery
                && let Some(charge) = bat.series.iter().find(|m| m.key == "charge")
            {
                push_tile(
                    &mut out,
                    &bat.key,
                    &charge.key,
                    &charge.label,
                    TileStyle::Compact,
                );
            }
        }
        DashboardPreset::GamingLoad => {
            if let Some(cpu) = cpu {
                push_tile(
                    &mut out,
                    &cpu.key,
                    "total",
                    "Использование",
                    TileStyle::Chart,
                );
                if let Some((k, label)) = find_cpu_temp(cpu) {
                    push_tile(&mut out, &cpu.key, k, label, TileStyle::Chart);
                }
                if let Some(power) = cpu.diagnostics.get("cpu-0-power") {
                    push_tile(
                        &mut out,
                        &cpu.key,
                        &power.series.key,
                        &power.series.label,
                        TileStyle::Chart,
                    );
                }
            }
            if let Some(gpu) = gpu {
                if let Some(busy) = gpu
                    .series
                    .iter()
                    .find(|m| m.key == "busy")
                    .or(gpu.series.first())
                {
                    push_tile(&mut out, &gpu.key, &busy.key, &busy.label, TileStyle::Chart);
                }
                for (key, style) in [
                    ("gpu-temp", TileStyle::Chart),
                    ("gpu-hotspot", TileStyle::Chart),
                    ("gpu-vram-temp", TileStyle::Compact),
                    ("gpu-power", TileStyle::Chart),
                ] {
                    if let Some(sensor) = gpu.diagnostics.get(key) {
                        push_tile(
                            &mut out,
                            &gpu.key,
                            &sensor.series.key,
                            &sensor.series.label,
                            style,
                        );
                    }
                }
                if let Some(vram) = gpu.series.iter().find(|m| m.key == "vram") {
                    push_tile(&mut out, &gpu.key, &vram.key, &vram.label, TileStyle::Chart);
                }
            }
            if let Some(ram) = ram
                && let Some(first) = ram.series.first()
            {
                push_tile(
                    &mut out,
                    &ram.key,
                    &first.key,
                    &first.label,
                    TileStyle::Chart,
                );
            }
            if let Some(disk) = disk {
                if let Some(first) = disk.series.first() {
                    push_tile(
                        &mut out,
                        &disk.key,
                        &first.key,
                        &first.label,
                        TileStyle::Compact,
                    );
                }
                if disk.diagnostics.disk_temperatures.contains_key(&0) {
                    push_tile(
                        &mut out,
                        &disk.key,
                        DISK_TEMP_KEY,
                        "Температура диска",
                        TileStyle::Compact,
                    );
                }
            }
        }
        DashboardPreset::Sensors => {
            if let Some(cpu) = cpu {
                if let Some((k, label)) = find_cpu_temp(cpu) {
                    push_tile(&mut out, &cpu.key, k, label, TileStyle::Chart);
                }
                if let Some(power) = cpu.diagnostics.get("cpu-0-power") {
                    push_tile(
                        &mut out,
                        &cpu.key,
                        &power.series.key,
                        &power.series.label,
                        TileStyle::Chart,
                    );
                }
                for sensor in cpu
                    .diagnostics
                    .sensors
                    .iter()
                    .filter(|s| {
                        s.series.key.contains("-ccd-") || s.series.key.ends_with("-core-max")
                    })
                    .take(4)
                {
                    push_tile(
                        &mut out,
                        &cpu.key,
                        &sensor.series.key,
                        &sensor.series.label,
                        TileStyle::Compact,
                    );
                }
            }
            if let Some(gpu) = gpu {
                for key in [
                    "gpu-temp",
                    "gpu-hotspot",
                    "gpu-vram-temp",
                    "gpu-power",
                    "gpu-core-v",
                    "gpu-clock",
                    "gpu-fan",
                ] {
                    if let Some(sensor) = gpu.diagnostics.get(key) {
                        push_tile(
                            &mut out,
                            &gpu.key,
                            &sensor.series.key,
                            &sensor.series.label,
                            if matches!(key, "gpu-temp" | "gpu-hotspot" | "gpu-power") {
                                TileStyle::Chart
                            } else {
                                TileStyle::Compact
                            },
                        );
                    }
                }
                if let Some(rail) = gpu.diagnostics.sensors.iter().find(|s| {
                    s.series.key.starts_with("rail-input-")
                        || s.series.key.starts_with("rail-connector-W")
                }) {
                    push_tile(
                        &mut out,
                        &gpu.key,
                        &rail.series.key,
                        &rail.series.label,
                        TileStyle::Compact,
                    );
                }
            }
            if let Some(ram) = ram {
                for key in [
                    "ram-smu-FCLK",
                    "ram-smu-UCLK",
                    "ram-smu-MCLK",
                    "ram-smu-VSOC",
                ] {
                    if let Some(sensor) = ram.diagnostics.get(key) {
                        push_tile(
                            &mut out,
                            &ram.key,
                            &sensor.series.key,
                            &sensor.series.label,
                            TileStyle::Compact,
                        );
                    }
                }
                for pmic in ram
                    .diagnostics
                    .sensors
                    .iter()
                    .filter(|s| s.series.key.starts_with("ram-pmic-"))
                    .take(4)
                {
                    push_tile(
                        &mut out,
                        &ram.key,
                        &pmic.series.key,
                        &pmic.series.label,
                        TileStyle::Compact,
                    );
                }
            }
            for d in s.resources.iter().filter(|r| r.kind == Kind::Disk) {
                if d.diagnostics.disk_temperatures.contains_key(&0) {
                    push_tile(
                        &mut out,
                        &d.key,
                        DISK_TEMP_KEY,
                        "Температура диска",
                        TileStyle::Compact,
                    );
                }
            }
        }
        DashboardPreset::Custom => {}
    }
    out
}

fn is_virtual_network_name(r: &Resource) -> bool {
    let lower = format!("{} {}", r.title, r.model).to_lowercase();
    [
        "vswitch",
        "default switch",
        "loopback",
        "подключение по локальной сети*",
        "local area connection*",
        "hyper-v",
        "wsl",
        "teredo",
        "isatap",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

#[derive(Clone, Copy, Debug, Default)]
struct DeviceActivityState {
    promoted: bool,
    active_since: Option<Instant>,
    last_active_at: Option<Instant>,
}

/// Hysteresis tracker preventing empty USB/SD card readers and idle virtual
/// adapters from popping in on short polling blips or flapping out immediately.
#[derive(Default)]
pub(super) struct DeviceActivityTracker {
    states: BTreeMap<String, DeviceActivityState>,
}

impl DeviceActivityTracker {
    pub(super) fn observe(&mut self, s: &Snapshot) {
        let present: BTreeSet<&str> = s.resources.iter().map(|r| r.key.as_str()).collect();
        self.states.retain(|k, _| present.contains(k.as_str()));

        for r in &s.resources {
            if !is_dormant_candidate(r) {
                self.states.remove(&r.key);
                continue;
            }
            let state = self.states.entry(r.key.clone()).or_default();
            if has_meaningful_activity(r) {
                state.last_active_at = Some(s.at);
                let since = *state.active_since.get_or_insert(s.at);
                if !state.promoted && s.at.saturating_duration_since(since) >= ACTIVATE_AFTER {
                    state.promoted = true;
                }
            } else {
                state.active_since = None;
                if state.promoted
                    && state
                        .last_active_at
                        .is_none_or(|t| s.at.saturating_duration_since(t) >= DEACTIVATE_AFTER)
                {
                    state.promoted = false;
                }
            }
        }
    }

    pub(super) fn is_inactive(&self, r: &Resource) -> bool {
        is_dormant_candidate(r) && !self.states.get(&r.key).is_some_and(|st| st.promoted)
    }
}

fn is_dormant_candidate(r: &Resource) -> bool {
    match r.kind {
        Kind::Network => detail(r, "Состояние") == Some("Отключено") || is_virtual_network_name(r),
        Kind::Disk => {
            let removable = detail(r, "Тип").is_some_and(|t| {
                let lower = t.to_lowercase();
                lower.contains("usb") || lower.contains("съём") || lower.contains("removable")
            });
            let no_drive_letter = !r.title.contains(':');
            let no_capacity = detail(r, "Ёмкость").is_none();
            removable && no_drive_letter && no_capacity
        }
        Kind::Cpu | Kind::Memory | Kind::Gpu | Kind::Npu | Kind::Battery => false,
    }
}

fn has_meaningful_activity(r: &Resource) -> bool {
    match r.kind {
        Kind::Disk => {
            let busy = r
                .series
                .iter()
                .find(|m| m.key == "busy")
                .or_else(|| r.series.first())
                .is_some_and(|m| m.value.is_some_and(|v| v >= 0.5));
            let io = r
                .series
                .iter()
                .filter(|m| matches!(m.key.as_str(), "read" | "write"))
                .any(|m| m.value.is_some_and(|v| v > 0.0));
            busy || io
        }
        Kind::Network => {
            detail(r, "Состояние") != Some("Отключено")
                && r.series
                    .iter()
                    .filter(|m| matches!(m.key.as_str(), "send" | "receive"))
                    .any(|m| m.value.is_some_and(|v| v > 0.0))
        }
        Kind::Cpu | Kind::Memory | Kind::Gpu | Kind::Npu | Kind::Battery => true,
    }
}

pub(super) fn dashboard_summary(s: &Snapshot) -> String {
    let mut parts = Vec::new();
    if let Some(cpu) = s.resources.iter().find(|r| r.kind == Kind::Cpu)
        && let Some(m) = cpu.series.first()
    {
        parts.push(format!("{} {}", cpu.title, m.unit.format(m.value)));
    }
    if let Some(ram) = s.resources.iter().find(|r| r.kind == Kind::Memory)
        && let Some(m) = ram.series.first()
        && let (Some(used), Some(cap)) = (m.value, m.limit)
        && cap > 0.0
    {
        parts.push(format!(
            "{} {:.0} %",
            tm_windows::i18n::tr("ОЗУ"),
            used / cap * 100.0
        ));
    }
    if let Some(gpu) = primary_gpu(s)
        && let Some(m) = gpu
            .series
            .iter()
            .find(|m| m.key == "busy")
            .or(gpu.series.first())
    {
        parts.push(format!("GPU {}", m.unit.format(m.value)));
    }
    parts.join(" · ")
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use std::time::Instant;
    use tm_windows::performance::diagnostics::{Diagnostics, DiskTemperature, Sensor};

    pub(in crate::performance) fn sample_snapshot() -> Snapshot {
        let mut cpu = Resource {
            diagnostics: Diagnostics::default(),
            disk_index: None,
            key: "cpu".into(),
            title: "ЦП".into(),
            model: "AMD Ryzen 9".into(),
            kind: Kind::Cpu,
            series: vec![
                Series::new(
                    "total",
                    "Использование",
                    Unit::Percent,
                    Some(27.0),
                    Some(100.0),
                ),
                Series::new(
                    "kernel",
                    "Время ядра",
                    Unit::Percent,
                    Some(9.0),
                    Some(100.0),
                ),
                Series::new("core-0-0", "ЦП 0", Unit::Percent, Some(30.0), Some(100.0)),
            ],
            details: vec![("Частота".into(), "5,47 ГГц".into())],
            composition: vec![],
        };
        cpu.diagnostics.sensors.push(Sensor {
            series: Series::new(
                "cpu-0-temp",
                "Температура пакета",
                Unit::Celsius,
                Some(65.0),
                None,
            ),
            source: "TM · датчики CPU",
        });
        cpu.diagnostics.sensors.push(Sensor {
            series: Series::new(
                "cpu-0-power",
                "Мощность пакета",
                Unit::Watts,
                Some(144.8),
                None,
            ),
            source: "TM · датчики CPU",
        });
        cpu.diagnostics.sensors.push(Sensor {
            series: Series::new(
                "cpu-0-ccd-1",
                "CCD 1 (Tdie)",
                Unit::Celsius,
                Some(61.0),
                None,
            ),
            source: "TM · датчики CPU",
        });

        let ram = Resource {
            diagnostics: Diagnostics::default(),
            disk_index: None,
            key: "ram".into(),
            title: "Память".into(),
            model: "DDR5".into(),
            kind: Kind::Memory,
            series: vec![Series::new(
                "used",
                "Используется",
                Unit::Bytes,
                Some(29.3 * 1024_f64.powi(3)),
                Some(61.6 * 1024_f64.powi(3)),
            )],
            details: vec![],
            composition: vec![],
        };

        let mut gpu = Resource {
            diagnostics: Diagnostics::default(),
            disk_index: None,
            key: "gpu-0".into(),
            title: "GPU 0".into(),
            model: "RTX 5080".into(),
            kind: Kind::Gpu,
            series: vec![
                Series::new(
                    "busy",
                    "Общая загрузка",
                    Unit::Percent,
                    Some(42.0),
                    Some(100.0),
                ),
                Series::new(
                    "vram",
                    "Видеопамять",
                    Unit::Bytes,
                    Some(4.0 * 1024_f64.powi(3)),
                    Some(16.0 * 1024_f64.powi(3)),
                ),
            ],
            details: vec![],
            composition: vec![],
        };
        gpu.diagnostics.sensors.push(Sensor {
            series: Series::new(
                "gpu-temp",
                "Температура GPU",
                Unit::Celsius,
                Some(58.0),
                None,
            ),
            source: "NVML",
        });
        gpu.diagnostics.sensors.push(Sensor {
            series: Series::new("gpu-hotspot", "Hotspot", Unit::Celsius, Some(69.0), None),
            source: "TM · NVIDIA / PawnIO",
        });
        gpu.diagnostics.sensors.push(Sensor {
            series: Series::new(
                "gpu-power",
                "Мощность видеокарты",
                Unit::Watts,
                Some(220.0),
                None,
            ),
            source: "NVML",
        });

        let mut disk = Resource {
            diagnostics: Diagnostics::default(),
            disk_index: Some(0),
            key: "disk-0".into(),
            title: "Диск 0 C:".into(),
            model: "NVMe".into(),
            kind: Kind::Disk,
            series: vec![Series::new(
                "active",
                "Активность",
                Unit::Percent,
                Some(12.0),
                Some(100.0),
            )],
            details: vec![
                ("Тип".into(), "SSD (NVMe)".into()),
                ("Ёмкость".into(), "1 ТБ".into()),
            ],
            composition: vec![],
        };
        disk.diagnostics.disk_temperatures.insert(
            0,
            DiskTemperature {
                celsius: 44,
                source: "NVMe SMART",
            },
        );

        let empty_usb = Resource {
            diagnostics: Diagnostics::default(),
            disk_index: Some(5),
            key: "disk-5".into(),
            title: "Диск 5".into(),
            model: "Card Reader".into(),
            kind: Kind::Disk,
            series: vec![Series::new(
                "active",
                "Активность",
                Unit::Percent,
                Some(0.0),
                Some(100.0),
            )],
            details: vec![("Тип".into(), "USB-накопитель".into())],
            composition: vec![],
        };

        let ethernet = Resource {
            diagnostics: Diagnostics::default(),
            disk_index: None,
            key: "net-eth".into(),
            title: "Ethernet".into(),
            model: "Realtek".into(),
            kind: Kind::Network,
            series: vec![
                Series::new(
                    "send",
                    "Отправка",
                    Unit::BitsPerSecond,
                    Some(1_000_000.0),
                    None,
                ),
                Series::new(
                    "receive",
                    "Получение",
                    Unit::BitsPerSecond,
                    Some(13_000_000.0),
                    None,
                ),
            ],
            details: vec![("Состояние".into(), "Подключено".into())],
            composition: vec![],
        };

        let vswitch = Resource {
            diagnostics: Diagnostics::default(),
            disk_index: None,
            key: "net-vswitch".into(),
            title: "vSwitch (Default Switch)".into(),
            model: "Hyper-V".into(),
            kind: Kind::Network,
            series: vec![
                Series::new("send", "Отправка", Unit::BitsPerSecond, Some(0.0), None),
                Series::new("receive", "Получение", Unit::BitsPerSecond, Some(0.0), None),
            ],
            details: vec![("Состояние".into(), "Подключено".into())],
            composition: vec![],
        };

        let disconnected = Resource {
            diagnostics: Diagnostics::default(),
            disk_index: None,
            key: "net-off".into(),
            title: "Wi-Fi".into(),
            model: "Intel".into(),
            kind: Kind::Network,
            series: vec![],
            details: vec![("Состояние".into(), "Отключено".into())],
            composition: vec![],
        };

        Snapshot {
            paging: Default::default(),
            at: Instant::now(),
            cpu_percent: Some(27.0),
            memory_percent: Some(47.0),
            disk_percent: Some(12.0),
            network_percent: None,
            accelerators: Default::default(),
            resources: vec![
                cpu,
                ram,
                gpu,
                disk,
                empty_usb,
                ethernet,
                vswitch,
                disconnected,
            ],
        }
    }

    #[test]
    fn catalog_and_presets_resolve_real_metrics_without_per_core_noise() {
        let s = sample_snapshot();
        let catalog = catalog_metrics(&s);
        assert!(catalog.iter().any(|m| m.series.key == "total"));
        assert!(catalog.iter().any(|m| m.series.key == "cpu-0-power"));
        assert!(catalog.iter().any(|m| m.series.key == DISK_TEMP_KEY));
        assert!(!catalog.iter().any(|m| m.series.key.starts_with("core-")));

        for preset in [
            DashboardPreset::Basic,
            DashboardPreset::GamingLoad,
            DashboardPreset::Sensors,
        ] {
            let tiles = preset_tiles(preset, &s);
            assert!(!tiles.is_empty(), "preset {preset:?} should produce tiles");
            for tile in tiles {
                assert!(
                    resolve_metric(&s, &tile.metric).is_some(),
                    "unresolved preset tile {tile:?}"
                );
            }
        }
    }

    #[test]
    fn toggling_pins_materializes_custom_preset_and_round_trips_serde() {
        let s = sample_snapshot();
        let mut ws = PerformanceWorkspace::default();
        assert_eq!(ws.preset, DashboardPreset::Basic);
        ws.toggle_dashboard_metric(&s, "cpu", "cpu-0-ccd-1", "CCD 1", TileStyle::Compact);
        assert_eq!(ws.preset, DashboardPreset::Custom);
        assert!(ws.has_dashboard_metric(&s, "cpu", "cpu-0-ccd-1"));
        ws.toggle_overview_pin("cpu", "cpu-0-power");
        assert!(ws.has_overview_pin("cpu", "cpu-0-power"));
        ws.toggle_device_pin("gpu-0");
        assert!(ws.is_device_pinned("gpu-0"));
        ws.toggle_device_hidden("net-vswitch");
        assert!(ws.is_device_hidden("net-vswitch"));

        let json = serde_json::to_vec(&ws).unwrap();
        let restored: PerformanceWorkspace = serde_json::from_slice(&json).unwrap();
        assert_eq!(restored, ws);

        let empty: PerformanceWorkspace = serde_json::from_str("{}").unwrap();
        assert_eq!(empty, PerformanceWorkspace::default());
    }

    #[test]
    fn inactive_classifier_hides_empty_virtual_and_usb_slots_only() {
        let s = sample_snapshot();
        let tracker = DeviceActivityTracker::default();
        let find = |k: &str| s.resources.iter().find(|r| r.key == k).unwrap();
        assert!(!tracker.is_inactive(find("cpu")));
        assert!(!tracker.is_inactive(find("ram")));
        assert!(!tracker.is_inactive(find("gpu-0")));
        assert!(!tracker.is_inactive(find("disk-0")));
        assert!(!tracker.is_inactive(find("net-eth")));
        assert!(tracker.is_inactive(find("disk-5")));
        assert!(tracker.is_inactive(find("net-vswitch")));
        assert!(tracker.is_inactive(find("net-off")));
    }

    #[test]
    fn activity_tracker_ignores_short_polling_blips_and_holds_promoted_devices_for_120s() {
        let base = Instant::now();
        let make_snap = |secs: u64, busy: f64, read_bps: f64, mounted: bool| {
            let mut s = sample_snapshot();
            s.at = base + Duration::from_secs(secs);
            let disk = s.resources.iter_mut().find(|r| r.key == "disk-5").unwrap();
            disk.series = vec![
                Series::new("busy", "Активность", Unit::Percent, Some(busy), Some(100.0)),
                Series::new("read", "Чтение", Unit::BytesPerSecond, Some(read_bps), None),
            ];
            if mounted {
                disk.title = "Диск 5 E:".into();
                disk.details.push(("Ёмкость".into(), "64 ГБ".into()));
            }
            s
        };
        let is_hidden = |tracker: &DeviceActivityTracker, s: &Snapshot| {
            let disk = s.resources.iter().find(|r| r.key == "disk-5").unwrap();
            tracker.is_inactive(disk)
        };

        let mut tracker = DeviceActivityTracker::default();

        // Micro-noise (< 0.5% busy, 0 B/s) never promotes.
        for t in 0..10 {
            let s = make_snap(t, 0.05, 0.0, false);
            tracker.observe(&s);
            assert!(is_hidden(&tracker, &s), "noise promoted at t={t}");
        }

        // Short 1–2s media polling spikes break before ACTIVATE_AFTER (4s).
        for (t, busy) in [(10, 2.0), (11, 2.0), (12, 0.0), (13, 3.0), (14, 0.0)] {
            let s = make_snap(t, busy, 0.0, false);
            tracker.observe(&s);
            assert!(is_hidden(&tracker, &s), "short spike promoted at t={t}");
        }

        // Sustained activity for 4s promotes the device.
        for t in 20..24 {
            let s = make_snap(t, 2.0, 0.0, false);
            tracker.observe(&s);
            assert!(is_hidden(&tracker, &s), "promoted too early at t={t}");
        }
        let s = make_snap(24, 2.0, 0.0, false);
        tracker.observe(&s);
        assert!(!is_hidden(&tracker, &s), "expected promotion at t=24");

        // Stays visible while idle during the 120s cooldown.
        let s = make_snap(100, 0.0, 0.0, false);
        tracker.observe(&s);
        assert!(!is_hidden(&tracker, &s), "collapsed before 120s at t=100");

        // Brief activity at t=100 resets the 120s cooldown.
        let s = make_snap(100, 1.5, 4096.0, false);
        tracker.observe(&s);
        assert!(!is_hidden(&tracker, &s));

        let s = make_snap(219, 0.0, 0.0, false);
        tracker.observe(&s);
        assert!(!is_hidden(&tracker, &s), "collapsed at 119s idle");

        let s = make_snap(220, 0.0, 0.0, false);
        tracker.observe(&s);
        assert!(is_hidden(&tracker, &s), "expected collapse at 120s idle");

        // Inserting media (capacity + drive letter) makes it visible immediately.
        let s = make_snap(221, 0.0, 0.0, true);
        tracker.observe(&s);
        assert!(
            !is_hidden(&tracker, &s),
            "mounted media should show immediately"
        );
    }
}
