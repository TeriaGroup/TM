//! One-shot, autonomous GPU hotspot inspection, shared by the GUI and `--hotspot`.
use super::{Kind, Monitor, Resource, Unit, devices, thermal};
use serde::Serialize;
use std::{
    fmt::Write,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub(crate) fn millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceState {
    NotInstalled,
    Stopped,
    Starting,
    Running,
    Other,
    AccessDenied,
    Unknown,
}
impl ServiceState {
    pub(super) fn read(name: &str) -> Self {
        use windows_sys::Win32::{
            Foundation::{ERROR_ACCESS_DENIED, ERROR_SERVICE_DOES_NOT_EXIST},
            System::Services::*,
        };
        match crate::management::services::query_state(name) {
            Ok(SERVICE_RUNNING) => Self::Running,
            Ok(SERVICE_START_PENDING) => Self::Starting,
            Ok(SERVICE_STOPPED) => Self::Stopped,
            Ok(_) => Self::Other,
            Err(e) => match e.raw_os_error().map(|x| x as u32) {
                Some(ERROR_SERVICE_DOES_NOT_EXIST) => Self::NotInstalled,
                Some(ERROR_ACCESS_DENIED) => Self::AccessDenied,
                _ => Self::Unknown,
            },
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::NotInstalled => "не установлена",
            Self::Stopped => "остановлена",
            Self::Starting => "запускается",
            Self::Running => "работает",
            Self::Other => "переходное состояние",
            Self::AccessDenied => "нет доступа к состоянию",
            Self::Unknown => "состояние неизвестно",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DieState {
    Measured,
    ServiceMissing,
    ServiceStopped,
    Offline,
    Timeout,
    DriverUnavailable,
    ClientMissing,
    ClientIncompatible,
    ModuleInvalid,
    ModuleRejected,
    OpenFailed,
    AccessDenied,
    Unsupported,
    ShortRead,
    NoValidPoints,
    NoPrimary,
    ReadFailed,
    DeviceLost,
    NoMatchingBoard,
    Ambiguous,
    Stale,
    Invalid,
    Legacy,
}
impl DieState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Measured => "Служба TM получила термоточки этой видеокарты.",
            Self::ServiceMissing => {
                "Служба датчиков TM не установлена. Запустите TM-Setup.exe: он установит и службу, и драйвер."
            }
            Self::ServiceStopped => "Служба датчиков TM установлена, но остановлена.",
            Self::Offline => "Нет связи со службой датчиков TM.",
            Self::Timeout => "За время проверки служба TM не предоставила новый снимок.",
            Self::DriverUnavailable => {
                "Служба TM доступна, но драйвер PawnIO не готов. Если установщик запросил перезагрузку, перезагрузите Windows."
            }
            Self::ClientMissing => {
                "Не найден клиент драйвера PawnIO. Восстановите компоненты из TM-Setup.exe."
            }
            Self::ClientIncompatible => {
                "Установленный клиент PawnIO не поддерживает нужный интерфейс."
            }
            Self::ModuleInvalid => "Встроенный термомодуль не прошёл проверку целостности.",
            Self::ModuleRejected => "Драйвер не загрузил подписанный термомодуль TM.",
            Self::OpenFailed => "Службе TM не удалось открыть сеанс драйвера PawnIO.",
            Self::AccessDenied => "Windows отклонила доступ к источнику термодатчиков.",
            Self::Unsupported => "Термомодуль не поддерживает этот адаптер или операцию.",
            Self::ShortRead => "Термомодуль вернул неполный блок датчиков кристалла.",
            Self::NoValidPoints => {
                "Ни у одной термоточки кристалла нет признака действительного измерения."
            }
            Self::NoPrimary => {
                "Дополнительные термоточки доступны, но канал hotspot (0) не дал показания."
            }
            Self::ReadFailed => "Драйвер не вернул показания термоточек кристалла.",
            Self::DeviceLost => {
                "Во время опроса потеряна связь с устройством. Служба повторно откроет сеанс."
            }
            Self::NoMatchingBoard => "Нет ответа термомодуля для этого экземпляра видеокарты.",
            Self::Ambiguous => "Не удалось однозначно сопоставить физическую видеокарту.",
            Self::Stale => "Измерение термоточек устарело.",
            Self::Invalid => "Ответ термомодуля имеет неверный формат.",
            Self::Legacy => "Служба прежней версии: время опроса отдельных каналов неизвестно.",
        }
    }
}
#[derive(Clone, Debug, Serialize)]
pub struct DieSample {
    pub state: DieState,
    pub win32: Option<i32>,
    pub sampled_ms: Option<u64>,
    pub points_c: [Option<f64>; 6],
}
impl DieSample {
    pub(super) fn empty(state: DieState) -> Self {
        Self {
            state,
            win32: None,
            sampled_ms: None,
            points_c: [None; 6],
        }
    }
    pub fn maximum(&self) -> Option<f64> {
        self.points_c.iter().copied().flatten().reduce(f64::max)
    }
}
#[derive(Clone, Debug, Serialize)]
pub struct Card {
    pub key: String,
    pub model: String,
    pub pnp: Option<String>,
    pub hotspot_c: Option<f64>,
    pub die_max_c: Option<f64>,
    pub source: Option<&'static str>,
    pub die: Option<DieSample>,
}
impl Card {
    pub fn matches(&self, r: &Resource) -> bool {
        self.key == r.key && self.model == r.model && self.pnp == r.diagnostics.pnp
    }
    pub fn text(&self) -> String {
        let mut text = format!(
            "{} · Hotspot: {}",
            self.model,
            Unit::Celsius.format(self.hotspot_c)
        );
        if let Some(source) = self.source {
            let _ = write!(text, " · {source}");
        }
        if let Some(d) = &self.die {
            let _ = write!(text, "\n{}", d.state.label());
            if let Some(e) = d.win32 {
                let _ = write!(text, " (Win32 {e})");
            }
            if let Some(max) = d.maximum() {
                let _ = write!(
                    text,
                    "\nМаксимум термоточек TM: {}. Каналы:",
                    Unit::Celsius.format(Some(max)),
                );
                for (i, c) in d.points_c.iter().enumerate() {
                    let _ = write!(text, "  {i}: {}", Unit::Celsius.format(*c));
                }
            }
        } else if self.hotspot_c.is_none() {
            text.push_str("\nДрайвер карты не предоставил отдельного показания hotspot.");
        }
        text
    }
}
#[derive(Debug, Serialize)]
pub struct Report {
    pub version: u8,
    pub checked_ms: u64,
    pub tm_service: ServiceState,
    pub pawnio: ServiceState,
    pub cards: Vec<Card>,
}
impl Report {
    pub fn checked_local(&self) -> String {
        self.checked_ms
            .checked_mul(10_000)
            .and_then(|t| t.checked_add(116_444_736_000_000_000))
            .and_then(|t| crate::format_file_time(t, true))
            .unwrap_or_else(|| "—".into())
    }
    pub fn has_measurement(&self) -> bool {
        self.cards.iter().any(|c| c.hotspot_c.is_some())
    }
    pub fn text(&self) -> String {
        let mut out = format!(
            "TM Hotspot · {}\nСлужбы: TM — {}; PawnIO — {}",
            self.checked_local(),
            self.tm_service.label(),
            self.pawnio.label()
        );
        if self.cards.is_empty() {
            out.push_str("\nАппаратные видеокарты не обнаружены.");
        }
        for c in &self.cards {
            let _ = write!(out, "\n\n{}", c.text());
            let _ = write!(out, "\n{}", c.pnp.as_deref().unwrap_or(&c.key));
        }
        out
    }
}
fn collect(adapters: &[devices::Adapter], drivers: &mut thermal::Drivers) -> Report {
    let mut resources = Vec::new();
    devices::gpus(
        &mut resources,
        adapters,
        Default::default(),
        Default::default(),
        Default::default(),
    );
    resources.retain(|r| r.kind == Kind::Gpu);
    for r in &mut resources {
        drivers.sample(r);
    }
    let tm_service = ServiceState::read("TMHardwareSensors");
    let pawnio = ServiceState::read("PawnIO");
    if resources
        .iter()
        .any(|r| r.diagnostics.vendor == Some(0x10de) && !r.diagnostics.linked_gpu)
    {
        thermal::Reader::fresh_gpu_frame(&mut resources, tm_service, Duration::from_secs(4));
    }
    // Same priority as ordinary monitoring: a native die maximum wins over the service fallback.
    // Other (non-hotspot) channel types never participate in this selection.
    let cards = resources
        .into_iter()
        .map(|r| {
            let h = r.diagnostics.get("gpu-hotspot");
            Card {
                key: r.key,
                model: r.model,
                pnp: r.diagnostics.pnp.clone(),
                hotspot_c: h.and_then(|s| s.series.value),
                die_max_c: r
                    .diagnostics
                    .die_probe
                    .as_ref()
                    .and_then(DieSample::maximum),
                source: h.map(|s| s.source),
                die: r.diagnostics.die_probe,
            }
        })
        .collect();
    Report {
        version: 1,
        checked_ms: millis(),
        tm_service,
        pawnio,
        cards,
    }
}
/// A read-only check; no task-manager window, settings file or external sensor application.
pub fn check() -> Report {
    use windows_sys::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
    let com = unsafe { CoInitializeEx(std::ptr::null(), COINIT_MULTITHREADED as u32) } >= 0;
    let report = {
        let adapters = devices::adapters();
        let mut drivers = thermal::Drivers::default();
        drivers.reconcile(&adapters);
        collect(&adapters, &mut drivers)
    };
    if com {
        unsafe {
            CoUninitialize();
        }
    }
    report
}
impl Monitor {
    /// Reuse the worker's vendor sessions without changing its sampling rate or histories.
    pub fn check_hotspot(&mut self) -> Report {
        let adapters = devices::adapters();
        self.sensor_drivers.reconcile(&adapters);
        collect(&adapters, &mut self.sensor_drivers)
    }
}
