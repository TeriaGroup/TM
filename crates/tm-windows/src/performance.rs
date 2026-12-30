mod battery;
pub mod benchmark;
mod devices;
pub mod scene_bench;
pub(crate) use devices::render_adapters;
pub mod diagnostics;
mod driver;
mod extra;
pub mod graphics;
mod hardware;
pub mod hotspot;
pub mod memory;
pub mod paging;
mod pcie;
mod pdh;
mod pnp;
mod storage;
pub mod stress;
mod thermal;
mod usb;

use hardware::Hardware;
use pdh::Query;
use std::{
    collections::{BTreeMap, HashMap},
    time::Instant,
};
use windows_sys::Win32::{
    Foundation::FILETIME,
    System::{
        ProcessStatus::{GetPerformanceInfo, PERFORMANCE_INFORMATION},
        SystemInformation::GetTickCount64,
        Threading::GetSystemTimes,
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Cpu,
    Memory,
    Disk,
    Network,
    Gpu,
    Npu,
    Battery,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Percent,
    Bytes,
    BytesPerSecond,
    BitsPerSecond,
    Milliseconds,
    Celsius,
    Watts,
    Volts,
    Amps,
    Mhz,
    Rpm,
    Cycles,
}

impl Unit {
    pub fn base_symbol(self) -> &'static str {
        let ru = match self {
            Self::Percent => "%",
            Self::Bytes => "Б",
            Self::BytesPerSecond => "Б/с",
            Self::BitsPerSecond => "бит/с",
            Self::Milliseconds => "мс",
            Self::Celsius => "°C",
            Self::Watts => "Вт",
            Self::Volts => "В",
            Self::Amps => "А",
            Self::Mhz => "МГц",
            Self::Rpm => "об/мин",
            Self::Cycles => "такт.",
        };
        if crate::i18n::current() == crate::i18n::Lang::Ru {
            return ru;
        }
        match ru {
            "Б" => "B",
            "Б/с" => "B/s",
            "бит/с" => "bit/s",
            "мс" => "ms",
            "Вт" => "W",
            "В" => "V",
            "А" => "A",
            "МГц" => "MHz",
            "об/мин" => "rpm",
            "такт." => "cycles",
            other => other,
        }
    }
    pub fn format(self, value: Option<f64>) -> String {
        crate::i18n::localize_units(self.format_ru(value))
    }
    fn format_ru(self, value: Option<f64>) -> String {
        let Some(v) = value.filter(|v| v.is_finite()) else {
            return "—".into();
        };
        match self {
            Self::Percent if v > 0. && v < 0.1 => "< 0,1 %".into(),
            Self::Percent if v > 0. && v < 1. => format!("{v:.1} %").replace('.', ","),
            Self::Percent => format!("{v:.0} %"),
            Self::Milliseconds => format!("{v:.1} мс").replace('.', ","),
            Self::Celsius => format!("{v:.1} °C").replace('.', ","),
            Self::Watts => format!("{v:.1} Вт").replace('.', ","),
            Self::Volts => format!("{v:.3} В").replace('.', ","),
            Self::Amps => format!("{v:.2} А").replace('.', ","),
            Self::Mhz => format!("{v:.0} МГц"),
            Self::Rpm => format!("{v:.0} об/мин"),
            Self::Cycles => format!("{} такт.", v.to_string().replace('.', ",")),
            Self::Bytes | Self::BytesPerSecond => {
                let units = ["Б", "КиБ", "МиБ", "ГиБ", "ТиБ"];
                let mut n = v;
                let mut i = 0;
                while n >= 1024.0 && i + 1 < units.len() {
                    n /= 1024.0;
                    i += 1;
                }
                let suffix = if self == Self::BytesPerSecond {
                    "/с"
                } else {
                    ""
                };
                if i == 0 {
                    format!("{n:.0} {}{suffix}", units[i])
                } else {
                    format!("{n:.1} {}{suffix}", units[i]).replace('.', ",")
                }
            }
            Self::BitsPerSecond => {
                let mut n = v;
                let mut i = 0;
                let units = ["бит/с", "Кбит/с", "Мбит/с", "Гбит/с", "Тбит/с"];
                while n >= 1000.0 && i + 1 < units.len() {
                    n /= 1000.0;
                    i += 1;
                }
                format!("{n:.1} {}", units[i]).replace('.', ",")
            }
        }
    }
}

/// Hardware capacities are exact. Use a smaller binary unit when two decimal
/// places would round the capacity (quarter units can be represented exactly).
pub fn format_cache_capacity(bytes: u64) -> String {
    for (unit, symbol) in [(1 << 30, "ГиБ"), (1 << 20, "МиБ"), (1 << 10, "КиБ")] {
        if bytes >= unit && bytes.is_multiple_of(unit / 4) {
            let quarters = bytes / (unit / 4);
            let fraction = ["", ",25", ",5", ",75"][(quarters % 4) as usize];
            return crate::i18n::localize_units(format!("{}{fraction} {symbol}", bytes / unit));
        }
    }
    crate::i18n::localize_units(format!("{bytes} Б"))
}

#[derive(Clone, Debug)]
pub struct Series {
    pub key: String,
    pub label: String,
    pub unit: Unit,
    pub value: Option<f64>,
    pub limit: Option<f64>,
}
impl Series {
    pub fn new(
        key: impl Into<String>,
        label: impl Into<String>,
        unit: Unit,
        value: Option<f64>,
        limit: Option<f64>,
    ) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            unit,
            value,
            limit,
        }
    }
}
#[derive(Clone, Debug)]
pub struct Resource {
    pub diagnostics: diagnostics::Diagnostics,
    pub disk_index: Option<u32>,
    pub key: String,
    pub title: String,
    pub model: String,
    pub kind: Kind,
    pub series: Vec<Series>,
    pub details: Vec<(String, String)>,
    pub composition: Vec<(&'static str, f64)>,
}
impl Resource {
    fn new(
        key: impl Into<String>,
        title: impl Into<String>,
        model: impl Into<String>,
        kind: Kind,
    ) -> Self {
        Self {
            diagnostics: Default::default(),
            disk_index: None,
            key: key.into(),
            title: title.into(),
            model: model.into(),
            kind,
            series: vec![],
            details: vec![],
            composition: vec![],
        }
    }
    fn add(&mut self, label: &str, value: impl ToString) {
        self.details.push((label.into(), value.to_string()));
    }
}
#[derive(Clone, Debug)]
pub struct Snapshot {
    pub paging: paging::Paging,
    pub at: Instant,
    pub cpu_percent: Option<f32>,
    pub memory_percent: Option<f32>,
    pub disk_percent: Option<f32>,
    pub network_percent: Option<f32>,
    pub resources: Vec<Resource>,
    pub accelerators: graphics::Sample,
}

pub use graphics::ProcessAccelerators;

pub struct Monitor {
    hwinfo_fallback: bool,
    sensor_reader: thermal::Reader,
    sensor_drivers: thermal::Drivers,
    last_graphics_filetime: Option<u64>,
    query: Query,
    hw: Hardware,
    last_times: Option<(u64, u64)>,
    last_network: HashMap<u64, (Instant, u64, u64)>,
    disks: storage::Inventory,
    batteries: battery::Inventory,
    adapters: Vec<devices::Adapter>,
    gpu_apis: devices::capabilities::Inventory,
    disk_roles: extra::DiskRoles,
    paging: paging::Reader,
    last_paging_sample: Option<Instant>,
    wifi: extra::Wifi,
    inventory_at: Instant,
}

pub(crate) fn wide_text(s: &[u16]) -> String {
    String::from_utf16_lossy(&s[..s.iter().position(|&c| c == 0).unwrap_or(s.len())])
}

impl Default for Monitor {
    fn default() -> Self {
        Self::new()
    }
}
impl Monitor {
    pub fn new() -> Self {
        let query = Query::new(&[
            ("cpu", r"\Processor Information(*)\% Processor Time"),
            ("kernel", r"\Processor Information(*)\% Privileged Time"),
            (
                "clock",
                r"\Processor Information(*)\% Processor Performance",
            ),
            ("modified", r"\Memory\Modified Page List Bytes"),
            ("free", r"\Memory\Free & Zero Page List Bytes"),
            ("paging_in", r"\Memory\Pages Input/sec"),
            ("paging_out", r"\Memory\Pages Output/sec"),
            ("freq", r"\Processor Information(*)\Processor Frequency"),
            ("parked", r"\Processor Information(*)\Parking Status"),
            (
                "zone_tenths",
                r"\Thermal Zone Information(*)\High Precision Temperature",
            ),
            ("zone_kelvin", r"\Thermal Zone Information(*)\Temperature"),
            ("disk_idle", r"\PhysicalDisk(*)\% Idle Time"),
            ("disk_read", r"\PhysicalDisk(*)\Disk Read Bytes/sec"),
            ("disk_write", r"\PhysicalDisk(*)\Disk Write Bytes/sec"),
            ("disk_latency", r"\PhysicalDisk(*)\Avg. Disk sec/Transfer"),
            ("gpu_engine", r"\GPU Engine(*)\Utilization Percentage"),
            ("gpu_local", r"\GPU Adapter Memory(*)\Dedicated Usage"),
            ("gpu_shared", r"\GPU Adapter Memory(*)\Shared Usage"),
            ("process_local", r"\GPU Process Memory(*)\Dedicated Usage"),
            ("process_shared", r"\GPU Process Memory(*)\Shared Usage"),
        ]);
        let mut adapters = devices::adapters();
        let mut sensor_drivers = thermal::Drivers::default();
        sensor_drivers.reconcile(&adapters);
        sensor_drivers.profiles(&mut adapters);
        let mut gpu_apis = devices::capabilities::Inventory::default();
        gpu_apis.apply(&mut adapters);
        Self {
            query,
            hwinfo_fallback: false,
            sensor_drivers,
            sensor_reader: Default::default(),
            last_graphics_filetime: None,
            hw: Hardware::read(),
            last_times: None,
            last_network: HashMap::new(),
            disks: storage::Inventory::default(),
            batteries: battery::Inventory::read(),
            adapters,
            gpu_apis,
            disk_roles: extra::DiskRoles::read(),
            paging: paging::Reader::new(),
            last_paging_sample: None,
            wifi: extra::Wifi::read(),
            inventory_at: Instant::now(),
        }
    }
    pub fn set_hwinfo_fallback(&mut self, enabled: bool) {
        self.hwinfo_fallback = enabled;
    }
    pub fn sample(&mut self) -> Snapshot {
        let at = Instant::now();
        let mut ticks = FILETIME::default();
        unsafe {
            windows_sys::Win32::System::SystemInformation::GetSystemTimeAsFileTime(&mut ticks);
        }
        let ticks = (u64::from(ticks.dwHighDateTime) << 32) | u64::from(ticks.dwLowDateTime);
        let cutoff = self.last_graphics_filetime.unwrap_or(ticks).min(ticks);
        let valid = self.query.collect();
        if valid {
            self.last_graphics_filetime = Some(ticks);
        }
        let values = |key| {
            if valid {
                self.query.values(key)
            } else {
                BTreeMap::new()
            }
        };
        let cpu = values("cpu");
        let freq = values("freq");
        let kernel = values("kernel");
        let mut info = PERFORMANCE_INFORMATION::default();
        let info = unsafe {
            (GetPerformanceInfo(&mut info, size_of::<PERFORMANCE_INFORMATION>() as u32) != 0)
                .then_some(info)
        };
        let fallback_cpu = system_times().and_then(|(idle, total)| {
            let (old_idle, old_total) = self.last_times.replace((idle, total))?;
            let elapsed = total.checked_sub(old_total)?;
            let idle = idle.checked_sub(old_idle)?;
            (elapsed > 0).then(|| 100.0 * elapsed.saturating_sub(idle) as f64 / elapsed as f64)
        });
        let busy = cpu
            .get("_Total")
            .copied()
            .or(fallback_cpu)
            .map(|v| v.clamp(0.0, 100.0));
        let mut processor = Resource::new("cpu", "ЦП", &self.hw.cpu, Kind::Cpu);
        processor.diagnostics.profile = self.hw.profile.clone();
        thermal::processor(&mut processor, values("zone_tenths"), values("zone_kelvin"));
        processor.series.push(Series::new(
            "total",
            "Использование",
            Unit::Percent,
            busy,
            Some(100.0),
        ));
        let mut cores = cpu
            .iter()
            .filter_map(|(key, value)| {
                let (group, num) = key.split_once(',')?;
                Some((
                    (group.parse::<usize>().ok()?, num.parse::<usize>().ok()?),
                    *value,
                ))
            })
            .collect::<Vec<_>>();
        cores.sort_unstable_by_key(|p| p.0);
        for (index, ((group, num), v)) in cores.into_iter().enumerate() {
            processor.series.push(Series::new(
                format!("core-{group}-{num}"),
                crate::i18n::fmt_tr("ЦП {0}", &[index.to_string()]),
                Unit::Percent,
                Some(v.clamp(0.0, 100.0)),
                Some(100.0),
            ));
        }
        for (key, v) in &cpu {
            if let Some(node) = key
                .strip_suffix(",_Total")
                .and_then(|n| n.parse::<u32>().ok())
            {
                processor.series.push(Series::new(
                    format!("node-{node}"),
                    format!("NUMA {node}"),
                    Unit::Percent,
                    Some(v.min(100.0)),
                    Some(100.0),
                ));
            }
        }
        let virtualized = unsafe {
            windows_sys::Win32::System::Threading::IsProcessorFeaturePresent(
                windows_sys::Win32::System::Threading::PF_VIRT_FIRMWARE_ENABLED,
            ) != 0
        };
        processor.add(
            "Аппаратная виртуализация",
            if virtualized {
                "Включена"
            } else {
                "Выключена"
            },
        );
        processor.series.push(Series::new(
            "kernel",
            "Время ядра",
            Unit::Percent,
            kernel.get("_Total").copied().map(|p| p.min(100.0)),
            Some(100.0),
        ));
        let logical = crate::logical_cpus();
        hardware::processor_counters(&mut processor, logical, &values("parked"), &freq);
        // A base frequency from processor 0 does not describe all classes of a hybrid CPU.
        let common_base = self
            .hw
            .rated_mhz
            .filter(|_| self.hw.core_classes.len() <= 1);
        let effective_mhz = common_base.and_then(|base| {
            values("clock")
                .get("_Total")
                .map(|factor| factor / 100.0 * f64::from(base))
        });
        if let Some(v) = effective_mhz.or_else(|| freq.get("_Total").copied()) {
            processor.add(
                "Частота",
                crate::i18n::localize_units(format!("{:.2} ГГц", v / 1000.0)),
            );
        }
        if let Some(v) = common_base {
            processor.add(
                "Базовая частота",
                crate::i18n::localize_units(format!("{:.2} ГГц", f64::from(v) / 1000.0)),
            );
        }
        if self.hw.sockets > 0 {
            processor.add("Сокетов", self.hw.sockets);
        }
        if self.hw.cores > 0 {
            processor.add("Ядер", self.hw.cores);
        }
        processor.add("Логических процессоров", logical);
        for (i, bytes) in self.hw.caches.iter().enumerate() {
            if *bytes > 0 {
                processor.add(
                    &crate::i18n::fmt_tr("Кэш L{0} · всего", &[(i + 1).to_string()]),
                    format_cache_capacity(*bytes),
                );
            }
        }
        if let Some(i) = info {
            processor.add("Процессы", i.ProcessCount);
            processor.add("Потоки", i.ThreadCount);
            processor.add("Дескрипторы", i.HandleCount);
        }
        let secs = unsafe { GetTickCount64() } / 1000;
        processor.add(
            "Время работы",
            format!(
                "{}:{:02}:{:02}:{:02}",
                secs / 86400,
                secs / 3600 % 24,
                secs / 60 % 60,
                secs % 60
            ),
        );
        let mut memory = Resource::new(
            "ram",
            "Память",
            self.hw.ram_type.unwrap_or(""),
            Kind::Memory,
        );
        memory.diagnostics.modules = self.hw.modules.clone();
        memory.diagnostics.largest_data_cache = self.hw.largest_data_cache;
        memory.diagnostics.undescribed_slots = self.hw.undescribed_slots;
        let mut memory_percent = None;
        let used =
            info.map(|i| (i.PhysicalTotal.saturating_sub(i.PhysicalAvailable) * i.PageSize) as f64);
        let total = info.map(|i| (i.PhysicalTotal * i.PageSize) as f64);
        if let (Some(used), Some(total)) = (used, total)
            && total > 0.0
        {
            memory_percent = Some((100.0 * used / total) as f32);
        }
        memory.series.push(Series::new(
            "used",
            "Использование памяти",
            Unit::Bytes,
            used,
            total,
        ));
        if let Some(i) = info {
            let m = |pages: usize| Unit::Bytes.format(Some(pages as f64 * i.PageSize as f64));
            memory.add("Доступно", m(i.PhysicalAvailable));
            let available = i.PhysicalAvailable as f64 * i.PageSize as f64;
            let used = used.unwrap_or(0.0);
            if let (Some(modified), Some(free)) = (
                valid.then(|| self.query.scalar("modified")).flatten(),
                valid.then(|| self.query.scalar("free")).flatten(),
            ) {
                let modified = modified.min(used);
                let free = free.min(available);
                memory.composition = vec![
                    ("Используется", used - modified),
                    ("Изменено", modified),
                    ("Ожидание", available - free),
                    ("Свободно", free),
                ];
                memory.add(
                    "Кэшировано",
                    Unit::Bytes.format(Some(modified + available - free)),
                );
            } else {
                memory.composition = vec![("Используется", used), ("Доступно", available)];
            }
            memory.add(
                "Выделено",
                format!("{} / {}", m(i.CommitTotal), m(i.CommitLimit)),
            );
            memory.add("Системный кэш", m(i.SystemCache));
            memory.add("Выгружаемый пул", m(i.KernelPaged));
            memory.add("Невыгружаемый пул", m(i.KernelNonpaged));
        }
        if let Some(bytes) = self.hw.installed_ram {
            memory.add("Установлено", Unit::Bytes.format(Some(bytes as f64)));
            if let Some(total) = total.filter(|t| *t <= bytes as f64) {
                memory.add(
                    "Зарезервировано аппаратно",
                    Unit::Bytes.format(Some(bytes as f64 - total)),
                );
            }
        }
        if let Some(speed) = self.hw.ram_speed {
            memory.add(
                "Скорость",
                crate::i18n::localize_units(format!("{speed} МТ/с")),
            );
        }
        if self.hw.undescribed_slots > 0 {
            memory.add(
                "Слоты SMBIOS",
                crate::i18n::fmt_tr(
                    "Занято: {0} · пусто: {1} · без описания: {2}",
                    &[
                        self.hw.occupied.to_string(),
                        (self.hw.memory_slots - self.hw.occupied).to_string(),
                        self.hw.undescribed_slots.to_string(),
                    ],
                ),
            );
        } else if self.hw.memory_slots > 0 {
            memory.add(
                "Использовано гнёзд",
                crate::i18n::fmt_tr(
                    "{0} из {1}",
                    &[
                        self.hw.occupied.to_string(),
                        self.hw.memory_slots.to_string(),
                    ],
                ),
            );
        }
        if let Some(form) = self.hw.ram_form {
            memory.add("Форм-фактор", form);
        }
        let rebuild = at.duration_since(self.inventory_at).as_secs() >= 30;
        if rebuild {
            self.adapters = devices::adapters();
            self.sensor_drivers.reconcile(&self.adapters);
            self.sensor_drivers.profiles(&mut self.adapters);
            self.gpu_apis.apply(&mut self.adapters);
            self.disk_roles = extra::DiskRoles::read();
            self.paging = paging::Reader::new();
            self.wifi = extra::Wifi::read();
            self.batteries = battery::Inventory::read();
            self.inventory_at = at;
        }
        let mut paging = self.paging.sample(info);
        paging.gpus = self
            .adapters
            .iter()
            .filter_map(devices::Adapter::graphics_memory)
            .collect();
        let recent = self
            .last_paging_sample
            .replace(at)
            .is_some_and(|old| at.duration_since(old) <= paging::MAX_RATE_GAP);
        let paging_rate = |key| (valid && recent).then(|| self.query.scalar(key)).flatten();
        paging.add_series(
            &mut memory,
            paging_rate("paging_in"),
            paging_rate("paging_out"),
        );
        let mut resources = vec![processor, memory];
        self.batteries.sample(&mut resources);
        self.disks.update();
        devices::disks(
            &mut resources,
            &self.disks,
            &self.disk_roles,
            &paging,
            values("disk_idle"),
            values("disk_read"),
            values("disk_write"),
            values("disk_latency"),
        );
        let disk_percent = resources
            .iter()
            .filter(|r| r.kind == Kind::Disk)
            .filter_map(|r| r.series.iter().find(|s| s.key == "busy")?.value)
            .reduce(f64::max)
            .map(|v| v as f32);
        let network_percent =
            devices::networks(&mut resources, &mut self.last_network, at, &self.wifi);
        let engines = values("gpu_engine");
        let local = values("gpu_local");
        let accelerators = devices::process_accelerators(
            &self.adapters,
            &engines,
            values("process_local"),
            values("process_shared"),
            &local,
            cutoff,
        );
        devices::gpus(
            &mut resources,
            &self.adapters,
            engines,
            local,
            values("gpu_shared"),
        );
        thermal::extend(
            &mut resources,
            &mut self.sensor_drivers,
            &mut self.sensor_reader,
            self.hwinfo_fallback,
        );
        Snapshot {
            paging,
            at,
            cpu_percent: busy.map(|x| x as f32),
            memory_percent,
            disk_percent,
            network_percent,
            resources,
            accelerators,
        }
    }
}

fn system_times() -> Option<(u64, u64)> {
    let mut idle = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    let ticks = |t: FILETIME| u64::from(t.dwLowDateTime) | (u64::from(t.dwHighDateTime) << 32);
    unsafe {
        (GetSystemTimes(&mut idle, &mut kernel, &mut user) != 0)
            .then(|| (ticks(idle), ticks(kernel) + ticks(user)))
    }
}

pub fn open_resource_monitor() -> std::io::Result<()> {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf, process::Command};
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
    let mut directory = [0u16; 32768];
    let length =
        unsafe { GetSystemDirectoryW(directory.as_mut_ptr(), directory.len() as u32) } as usize;
    if length == 0 || length >= directory.len() {
        return Err(std::io::Error::last_os_error());
    }
    let path = PathBuf::from(OsString::from_wide(&directory[..length])).join("resmon.exe");
    Command::new(path).spawn().map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn live_monitor_collects_memory_and_cpu_samples() {
        let mut mon = Monitor::new();
        let first = mon.sample();
        assert!(
            first
                .memory_percent
                .is_some_and(|x| (0.0..=100.0).contains(&x))
        );
        std::thread::sleep(std::time::Duration::from_millis(150));
        let second = mon.sample();
        assert!(
            second
                .cpu_percent
                .is_some_and(|x| (0.0..=100.0).contains(&x))
        );
        assert!(
            second
                .resources
                .iter()
                .any(|r| r.key == "ram" && r.series[0].value.is_some())
        );
    }
}
