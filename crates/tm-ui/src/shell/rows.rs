use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use tm_core::ProcessKey;
use tm_windows::details::activity::{DiskSource, Rates};
use tm_windows::details::{Group, Record};
use tm_windows::i18n::tr;
use tm_windows::performance::ProcessAccelerators;

mod lineage;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) enum Field {
    Name,
    Status,
    Pid,
    Cpu,
    Memory,
    Disk,
    DiskRead,
    DiskWrite,
    DiskIops,
    IoRead,
    IoWrite,
    WorkingSet,
    Network,
    User,
    Session,
    Threads,
    Handles,
    Priority,
    Parent,
    Path,
    Description,
    Publisher,
    CpuTime,
    Gpu,
    GpuEngine,
    GpuDedicated,
    GpuShared,
    GpuTotal,
    Commit,
    Npu,
    Extra(usize),
}

impl Field {
    pub const ALL: [Self; 30] = [
        Self::Name,
        Self::Status,
        Self::Pid,
        Self::Cpu,
        Self::Memory,
        Self::Gpu,
        Self::GpuDedicated,
        Self::GpuShared,
        Self::GpuEngine,
        Self::GpuTotal,
        Self::Commit,
        Self::Disk,
        Self::DiskRead,
        Self::DiskWrite,
        Self::DiskIops,
        Self::IoRead,
        Self::IoWrite,
        Self::WorkingSet,
        Self::Network,
        Self::User,
        Self::Session,
        Self::Threads,
        Self::Handles,
        Self::Priority,
        Self::Parent,
        Self::Path,
        Self::Description,
        Self::Publisher,
        Self::CpuTime,
        Self::Npu,
    ];

    pub fn title(self) -> &'static str {
        let text = match self {
            Self::Name => "Имя",
            Self::Status => "Состояние",
            Self::Pid => "ИД процесса",
            Self::Cpu => "ЦП",
            Self::Memory => "Память",
            Self::Disk => "Диск",
            Self::DiskRead => "Чтение диска",
            Self::DiskWrite => "Запись диска",
            Self::DiskIops => "Диск, оп/с",
            Self::IoRead => "Чтение I/O",
            Self::IoWrite => "Запись I/O",
            Self::WorkingSet => "Рабочий набор",
            Self::Network => "Сеть",
            Self::User => "Имя пользователя",
            Self::Session => "ИД сеанса",
            Self::Threads => "Потоки",
            Self::Handles => "Дескрипторы",
            Self::Priority => "Приоритет",
            Self::Parent => "Родительский PID",
            Self::Path => "Путь к образу",
            Self::Description => "Описание",
            Self::Publisher => "Издатель",
            Self::CpuTime => "Время ЦП",
            Self::Gpu => "GPU",
            Self::Npu => "NPU",
            Self::Extra(i) => tm_windows::details::extra::Extra::COLUMNS
                .get(i)
                .copied()
                .unwrap_or("Поле"),
            Self::GpuEngine => "Движок GPU",
            Self::GpuDedicated => "Видеопамять",
            Self::GpuShared => "Общая память GPU",
            Self::GpuTotal => "Память GPU, всего",
            Self::Commit => "Частная выделенная память",
        };
        tr(text)
    }

    pub fn width(self) -> f32 {
        match self {
            Self::Name => 235.0,
            Self::Pid | Self::Threads | Self::Handles | Self::Session => 98.0,
            Self::Cpu | Self::Gpu | Self::Npu => 73.0,
            Self::GpuDedicated => 110.,
            Self::GpuShared | Self::GpuEngine | Self::GpuTotal | Self::Commit => 165.0,
            Self::Memory => 73.0,
            Self::Disk => 92.0,
            Self::DiskRead
            | Self::DiskWrite
            | Self::DiskIops
            | Self::IoRead
            | Self::IoWrite
            | Self::WorkingSet => 125.,
            Self::Network => 73.0,
            Self::Status => 120.0,
            Self::User | Self::Description => 176.0,
            Self::Path => 280.0,
            Self::Priority | Self::Parent | Self::CpuTime => 122.0,
            Self::Publisher => 188.0,
            Self::Extra(i) => (12.0 + self.title().chars().count() as f32 * 8.0).max(if i == 1 {
                104.0
            } else {
                82.0
            }),
        }
    }
    pub fn help(self) -> Option<&'static str> {
        let text = match self {
            Self::Gpu => {
                "Самый занятый движок GPU за интервал. Для группы складывается время её процессов на одном движке. В заголовке — самый занятый GPU системы."
            }
            Self::GpuEngine => "Адаптер и движок, которому соответствует процент в столбце GPU.",
            Self::GpuDedicated => {
                "В заголовке — занятая выделенная память всех GPU. В строках — память, которую Windows учитывает за процессами. Один ресурс может учитываться у нескольких процессов, а для части памяти нет показаний по процессам."
            }
            Self::GpuShared => {
                "Системная ОЗУ, используемая GPU. Показана отдельно от выделенной видеопамяти."
            }
            Self::GpuTotal => {
                "Выделенная и общая память GPU вместе. Общие поверхности могут учитываться в нескольких процессах."
            }
            Self::Commit => {
                "Частная выделенная память (commit) процесса или группы. Это не размер рабочего набора в ОЗУ."
            }
            Self::Npu => {
                "Использование наиболее занятого движка нейронного процессора, если Windows публикует счётчики."
            }
            Self::Memory => "Оперативная память: частный рабочий набор.",
            Self::WorkingSet => {
                "Весь резидентный рабочий набор: частные и разделяемые страницы ОЗУ. Общие страницы могут повторяться в строках."
            }
            Self::Disk | Self::DiskRead | Self::DiskWrite | Self::DiskIops => {
                "В строках — физические чтения и записи процесса. Процент в заголовке «Диск» — активность самого занятого накопителя."
            }
            Self::IoRead | Self::IoWrite => {
                "Логический ввод-вывод процесса, включая кэш и устройства. Это не скорость физического диска."
            }
            Self::Network => {
                "Сетевые передачи процесса по ETW. Заголовок берётся со счётчиков интерфейсов; для строк Windows должна разрешить трассировку."
            }
            Self::Name => {
                "Имя исполняемого файла или приложения. Для группы показывается общее имя её процессов."
            }
            Self::Status => "Режим эффективности и состояние запуска процесса по данным Windows.",
            Self::Pid => {
                "Идентификатор процесса в Windows. Вместе со временем создания он отличает экземпляры с одинаковым PID после перезапуска."
            }
            Self::Cpu => {
                "Загрузка ЦП процессом за интервал в процентах от всех логических процессоров. 100% означает полную загрузку всех ядер."
            }
            Self::User => "Учётная запись Windows, от имени которой работает процесс.",
            Self::Session => "Номер сеанса Windows, в котором работает процесс.",
            Self::Threads => "Число потоков процесса на момент замера.",
            Self::Handles => {
                "Число открытых дескрипторов процесса: файлов, ключей реестра, объектов синхронизации и других объектов ядра."
            }
            Self::Priority => "Приоритет планирования процесса, заданный Windows приложению.",
            Self::Parent => "PID родительского процесса, запустившего этот процесс.",
            Self::Path => {
                "Полный путь к исполняемому файлу процесса, если Windows предоставила его для текущего уровня прав."
            }
            Self::Description => {
                "Описание из сведений о файле приложения, если оно записано производителем."
            }
            Self::Publisher => {
                "Подпись издателя из сведений о файле приложения, если она доступна."
            }
            Self::CpuTime => "Общее процессорное время процесса с момента его запуска.",
            _ => return None,
        };
        Some(tr(text))
    }

    pub fn numeric(self) -> bool {
        if self.metric() || matches!(self, Self::Extra(2..=20)) {
            return true;
        }
        matches!(
            self,
            Self::Cpu
                | Self::Memory
                | Self::Disk
                | Self::Network
                | Self::Pid
                | Self::Session
                | Self::Threads
                | Self::Handles
                | Self::Parent
                | Self::CpuTime
        )
    }

    pub fn metric(self) -> bool {
        matches!(
            self,
            Self::Cpu
                | Self::Memory
                | Self::Disk
                | Self::Network
                | Self::Gpu
                | Self::Npu
                | Self::GpuDedicated
                | Self::GpuShared
                | Self::GpuTotal
                | Self::Commit
                | Self::DiskRead
                | Self::DiskWrite
                | Self::DiskIops
                | Self::IoRead
                | Self::IoWrite
                | Self::WorkingSet
        )
    }
    fn read_number(self, r: &Record) -> Option<f64> {
        use crate::measures::Metric as M;
        let m = match self {
            Self::Cpu => M::Cpu,
            Self::Memory => M::Ram,
            Self::Disk => return r.activity.disk.map(Rates::bytes),
            Self::Network => M::Net,
            Self::DiskRead => M::DiskRead,
            Self::DiskWrite => M::DiskWrite,
            Self::DiskIops => M::Iops,
            Self::IoRead => M::IoRead,
            Self::IoWrite => M::IoWrite,
            Self::WorkingSet => M::Working,
            Self::Gpu => M::Gpu,
            Self::Npu => M::Npu,
            Self::GpuDedicated => M::Vram,
            Self::GpuShared => M::Shared,
            Self::GpuTotal => {
                return r
                    .graphics
                    .gpu
                    .dedicated
                    .zip(r.graphics.gpu.shared)
                    .map(|(a, b)| a.saturating_add(b) as f64);
            }
            Self::Commit => M::Commit,
            Self::Threads => M::Threads,
            Self::Handles => M::Handles,
            _ => return None,
        };
        m.read(r).map(|n| n.value())
    }
}

/// Scope of the efficiency indication for this displayed row. Command targets
/// use the underlying process record, even when a family supplies the indication.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum EfficiencyStatus {
    Process,
    GroupMember,
    Off,
    #[default]
    Unknown,
}

impl EfficiencyStatus {
    fn individual(value: Option<bool>) -> Self {
        match value {
            Some(true) => Self::Process,
            Some(false) => Self::Off,
            None => Self::Unknown,
        }
    }

    fn including(self, member: Option<bool>) -> Self {
        match (self, member) {
            (Self::Process, _) => Self::Process,
            (Self::GroupMember, _) | (_, Some(true)) => Self::GroupMember,
            (Self::Unknown, _) | (_, None) => Self::Unknown,
            (Self::Off, Some(false)) => Self::Off,
        }
    }

    pub fn active(self) -> Option<bool> {
        match self {
            Self::Process | Self::GroupMember => Some(true),
            Self::Off => Some(false),
            Self::Unknown => None,
        }
    }

    fn text(self) -> &'static str {
        match self {
            Self::Process => "Режим эффективности",
            Self::GroupMember => "Режим эффективности в группе",
            Self::Off | Self::Unknown => "",
        }
    }

    pub fn tooltip(self) -> Option<&'static str> {
        match self {
            Self::Process => Some("Этот процесс работает в режиме эффективности."),
            Self::GroupMember => {
                Some("Один или несколько дочерних процессов работают в режиме эффективности.")
            }
            Self::Off | Self::Unknown => None,
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Known<T> {
    value: Option<T>,
    missing: bool,
}
impl<T: Copy> From<Option<T>> for Known<T> {
    fn from(value: Option<T>) -> Self {
        Self {
            value,
            missing: value.is_none(),
        }
    }
}
impl<T: Copy> Known<T> {
    fn add(&mut self, v: Option<T>, join: impl FnOnce(T, T) -> T) {
        self.missing |= v.is_none();
        if let Some(v) = v {
            self.value = Some(self.value.map_or(v, |a| join(a, v)));
        }
    }
}
fn add_rates(a: Rates, b: Rates) -> Rates {
    Rates {
        read: a.read + b.read,
        write: a.write + b.write,
        iops: a.iops + b.iops,
    }
}
fn source_bit(s: DiskSource) -> u8 {
    match s {
        DiskSource::System => 1,
        DiskSource::Etw => 2,
        DiskSource::Waiting => 4,
        DiskSource::Unavailable => 8,
    }
}
#[derive(Clone, Default)]
pub(super) struct Usage {
    pub status: EfficiencyStatus,
    cpu: Known<f64>,
    ticks: Known<u64>,
    pub graphics: Arc<ProcessAccelerators>,
    pub members: usize,
    threads: u64,
    handles: Known<u64>,
    commit: Known<u64>,
    memory: Known<u64>,
    working_set: Known<u64>,
    disk: Known<Rates>,
    io: Known<Rates>,
    sources: u8,
    network: Known<f64>,
}

impl Usage {
    pub fn from_record(r: &Record) -> Self {
        Self {
            status: EfficiencyStatus::individual(r.efficiency),
            cpu: r.cpu.into(),
            ticks: r.cpu_ticks.into(),
            graphics: Arc::clone(&r.graphics),
            members: 1,
            threads: r.threads.into(),
            handles: r.handles.map(u64::from).into(),
            commit: r.extra.private_commit().into(),
            memory: r.memory.into(),
            working_set: r.extra.working_set.into(),
            disk: r.activity.disk.into(),
            io: r.activity.io.into(),
            sources: source_bit(r.activity.source),
            network: r.network_bps.into(),
        }
    }
    fn add(&mut self, r: &Record) {
        self.status = self.status.including(r.efficiency);
        // An unavailable counter must not masquerade as a complete group total.
        self.members += 1;
        self.threads += u64::from(r.threads);
        self.handles
            .add(r.handles.map(u64::from), u64::saturating_add);
        self.commit
            .add(r.extra.private_commit(), u64::saturating_add);
        self.cpu.add(r.cpu, |a, b| a + b);
        self.ticks.add(r.cpu_ticks, u64::saturating_add);
        self.memory.add(r.memory, u64::saturating_add);
        self.working_set
            .add(r.extra.working_set, u64::saturating_add);
        self.disk.add(r.activity.disk, add_rates);
        self.io.add(r.activity.io, add_rates);
        self.sources |= source_bit(r.activity.source);
        self.network.add(r.network_bps, |a, b| a + b);
    }
    pub fn disk_note(&self) -> &'static str {
        match self.sources & 3 {
            1 => DiskSource::System.label(),
            2 => DiskSource::Etw.label(),
            3 => "Физические операции: системные счётчики и ETW для разных процессов группы.",
            _ if self.sources & 4 != 0 => DiskSource::Waiting.label(),
            _ => DiskSource::Unavailable.label(),
        }
    }

    pub fn value(&self, field: Field) -> Option<f64> {
        let gpu = &self.graphics.gpu;
        match field {
            Field::Cpu => self.cpu.value,
            Field::CpuTime => self.ticks.value.map(|v| v as f64),
            Field::Gpu => gpu.percent.map(f64::from),
            Field::Npu => self.graphics.npu.percent.map(f64::from),
            Field::GpuDedicated => gpu.dedicated.map(|x| x as f64),
            Field::GpuShared => gpu.shared.map(|x| x as f64),
            Field::GpuTotal => gpu
                .dedicated
                .zip(gpu.shared)
                .map(|(a, b)| a.saturating_add(b) as f64),
            Field::Commit => self.commit.value.map(|x| x as f64),
            Field::Threads => Some(self.threads as f64),
            Field::Handles => self.handles.value.map(|x| x as f64),
            Field::Memory => self.memory.value.map(|x| x as f64),
            Field::WorkingSet => self.working_set.value.map(|x| x as f64),
            Field::Disk => self.disk.value.map(Rates::bytes),
            Field::DiskRead => self.disk.value.map(|v| v.read),
            Field::DiskWrite => self.disk.value.map(|v| v.write),
            Field::DiskIops => self.disk.value.map(|v| v.iops),
            Field::IoRead => self.io.value.map(|v| v.read),
            Field::IoWrite => self.io.value.map(|v| v.write),
            Field::Network => self.network.value,
            _ => None,
        }
    }

    pub fn partial(&self, field: Field) -> bool {
        let gaps = self.graphics.gpu.partial;
        match field {
            Field::Gpu | Field::GpuEngine => gaps[0],
            Field::GpuDedicated => gaps[1],
            Field::GpuShared => gaps[2],
            Field::GpuTotal => gaps[1] || gaps[2],
            Field::Npu => self.graphics.npu.partial[0],
            Field::Cpu => self.members > 1 && self.cpu.missing,
            Field::CpuTime => self.members > 1 && self.ticks.missing,
            Field::Handles => self.members > 1 && self.handles.missing,
            Field::Memory => self.members > 1 && self.memory.missing,
            Field::Commit => self.members > 1 && self.commit.missing,
            Field::WorkingSet => self.members > 1 && self.working_set.missing,
            Field::Disk | Field::DiskRead | Field::DiskWrite | Field::DiskIops => {
                self.members > 1 && self.disk.missing
            }
            Field::IoRead | Field::IoWrite => self.members > 1 && self.io.missing,
            Field::Network => self.members > 1 && self.network.missing,
            _ => false,
        }
    }
    pub fn heat(&self, field: Field) -> f32 {
        let Some(value) = self.value(field) else {
            return 0.0;
        };
        let unit = match field {
            Field::Cpu | Field::Gpu | Field::Npu => 25.0,
            Field::Memory
            | Field::GpuDedicated
            | Field::GpuShared
            | Field::GpuTotal
            | Field::WorkingSet
            | Field::Commit => 512.0 * 1024.0 * 1024.0,
            Field::Disk | Field::DiskRead | Field::DiskWrite | Field::IoRead | Field::IoWrite => {
                25e6
            }
            Field::DiskIops => 1000.,
            Field::Network => 12.5e6,
            _ => return 0.0,
        };
        (value / unit).clamp(0.0, 1.0).sqrt() as f32
    }
}

fn status_order(r: &Record, u: &Usage) -> Option<u8> {
    match u.status.active() {
        Some(true) => Some(2),
        _ if r.observed_only => Some(1),
        Some(false) => Some(0),
        None => None,
    }
}
pub(crate) fn priority(value: u32) -> &'static str {
    match value {
        0x40 => "Низкий",
        0x4000 => "Ниже среднего",
        0x20 => "Обычный",
        0x8000 => "Выше среднего",
        0x80 => "Высокий",
        0x100 => "Реального времени",
        _ => "—",
    }
}

pub(super) fn cell(field: Field, r: &Record, usage: &Usage, details: bool) -> String {
    let format_metric = |f: fn(f64) -> String| usage.value(field).map(f);
    let value = match field {
        Field::Name => Some(if details {
            r.name.clone()
        } else {
            r.display_name.clone()
        }),
        Field::Status => {
            return if r.observed_only && usage.status.text().is_empty() {
                "Только чтение".into()
            } else if usage.status == EfficiencyStatus::Unknown {
                "—".into()
            } else {
                usage.status.text().into()
            };
        }
        Field::Pid => Some(r.key.pid.to_string()),
        Field::Extra(i) => Some(r.extra.cell(i)),
        Field::GpuEngine => usage.graphics.gpu.engine.clone(),
        Field::Cpu => format_metric(super::resources::gpu_pct),
        Field::Gpu | Field::Npu => format_metric(super::resources::gpu_pct),
        Field::GpuDedicated
        | Field::GpuShared
        | Field::GpuTotal
        | Field::Commit
        | Field::Memory
        | Field::WorkingSet => format_metric(crate::management::format_bytes),
        Field::Disk | Field::DiskRead | Field::DiskWrite | Field::IoRead | Field::IoWrite => {
            format_metric(|v| format!("{}/с", crate::management::format_bytes(v)))
        }
        Field::DiskIops => format_metric(|v| format!("{v:.1}")),
        Field::Network => {
            format_metric(|v| tm_windows::performance::Unit::BitsPerSecond.format(Some(v * 8.)))
        }
        Field::User => (!r.user.is_empty()).then(|| r.user.clone()),
        Field::Session => Some(r.session.to_string()),
        Field::Threads => Some(usage.threads.to_string()),
        Field::Handles => usage.handles.value.map(|v| v.to_string()),
        Field::Priority => r.priority.map(|v| priority(v).to_owned()),
        Field::Parent => Some(r.parent.to_string()),
        Field::Publisher => (!r.publisher.is_empty()).then(|| r.publisher.clone()),
        Field::CpuTime => usage.ticks.value.map(|n| {
            let seconds = n / 10_000_000;
            format!(
                "{:02}:{:02}:{:02}",
                seconds / 3600,
                seconds / 60 % 60,
                seconds % 60
            )
        }),
        Field::Path => r.path.clone(),
        Field::Description => (!r.description.is_empty()).then(|| r.description.clone()),
    };
    let Some(mut value) = value else {
        return "—".into();
    };
    if usage.partial(field) {
        value.push('*');
    }
    if field.metric() {
        value.replace('.', ",")
    } else {
        value
    }
}

#[derive(Clone)]
pub(super) enum Entry {
    Section(usize, usize),
    Process {
        index: usize,
        count: usize,
        child: bool,
        usage: Usage,
    },
}

pub const GROUP_NAMES: [&str; 3] = ["Приложения", "Фоновые процессы", "Процессы Windows"];

fn group_index(group: Group) -> usize {
    match group {
        Group::App => 0,
        Group::Background => 1,
        Group::Windows => 2,
    }
}

fn sort_text(r: &Record, field: Field, details: bool) -> Option<&str> {
    let text = match field {
        Field::Name if details => &r.name,
        Field::Name => &r.display_name,
        Field::User => &r.user,
        Field::Path => return r.path.as_deref(),
        Field::Description => &r.description,
        Field::Publisher => &r.publisher,
        _ => return None,
    };
    (!text.is_empty()).then_some(text)
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ListingKey {
    snapshot: u64,
    sort: Field,
    descending: bool,
    grouped: bool,
    closed: [bool; 3],
    details: bool,
}

struct CachedListing {
    key: ListingKey,
    query: String,
    result: Rc<Listing>,
}

pub(super) struct Listing {
    pub source: Vec<usize>,
    vram: Known<u64>,
    pub vram_reported: usize,
    pub families: HashMap<usize, Usage>,
    pub family_keys: HashMap<usize, Vec<ProcessKey>>,
    positions: HashMap<ProcessKey, usize>,
    pub entries: Vec<Entry>,
    pub matched: usize,
    /// Before text, quick and bookmark filters, but inside the selected branch if any.
    pub total: usize,
}

impl Listing {
    fn new(records: &[Record], entries: Vec<Entry>, source: Vec<usize>, total: usize) -> Self {
        let mut positions = HashMap::with_capacity(entries.len());
        for (position, entry) in entries.iter().enumerate() {
            if let Entry::Process { index, .. } = *entry {
                positions.insert(records[index].key, position);
            }
        }
        // Sum the underlying matched PIDs, including folded groups and off-screen rows.
        let mut vram = Known::default();
        let mut vram_reported = 0;
        for &i in &source {
            let gpu = &records[i].graphics.gpu;
            vram.add(gpu.dedicated, u64::saturating_add);
            vram.missing |= gpu.partial[1];
            vram_reported += usize::from(gpu.dedicated.is_some());
        }
        Self {
            families: HashMap::new(),
            family_keys: HashMap::new(),
            vram,
            vram_reported,
            entries,
            matched: source.len(),
            source,
            total,
            positions,
        }
    }
    pub fn position(&self, key: ProcessKey) -> Option<usize> {
        self.positions.get(&key).copied()
    }
    pub fn process_vram_label(&self) -> String {
        let Some(bytes) = self.vram.value else {
            return "—".into();
        };
        let mut label = crate::management::format_bytes(bytes as f64);
        if self.vram.missing {
            label.push('*');
        }
        label
    }
}

fn optional<T>(
    a: Option<T>,
    b: Option<T>,
    compare: impl FnOnce(T, T) -> Ordering,
    descending: bool,
) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) => {
            if descending {
                compare(b, a)
            } else {
                compare(a, b)
            }
        }
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        _ => Ordering::Equal,
    }
}

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum QuickFilter {
    #[default]
    All,
    Apps,
    Background,
    Windows,
    Eco,
    Cpu,
    Memory,
}
impl QuickFilter {
    pub const ALL: [Self; 7] = [
        Self::All,
        Self::Apps,
        Self::Background,
        Self::Windows,
        Self::Eco,
        Self::Cpu,
        Self::Memory,
    ];
    pub fn title(self) -> &'static str {
        match self {
            Self::All => "Все процессы",
            Self::Apps => "Приложения",
            Self::Background => "Фоновые процессы",
            Self::Windows => "Процессы Windows",
            Self::Eco => "Режим эффективности",
            Self::Cpu => "ЦП > 5 %",
            Self::Memory => "ОЗУ > 512 МиБ",
        }
    }
    fn matches(self, r: &Record) -> bool {
        use tm_windows::details::Group;
        match self {
            Self::All => true,
            Self::Apps => r.group == Group::App,
            Self::Background => r.group == Group::Background,
            Self::Windows => r.group == Group::Windows,
            Self::Eco => r.efficiency == Some(true),
            Self::Cpu => r.cpu.is_some_and(|v| v > 5.),
            Self::Memory => r.memory.is_some_and(|n| n > 512 * 1048576),
        }
    }
}
pub(super) struct Branch {
    pub key: ProcessKey,
    pub name: String,
    snapshot: Option<u64>,
    members: Vec<usize>,
}
impl Branch {
    pub fn available(key: ProcessKey) -> bool {
        key.pid != 0 && key.created_at.is_some()
    }
}
pub(super) struct TableState {
    parsed: (String, super::query::Query),
    pub analysis: super::analytics::Panel,
    pub branch: Option<Branch>,
    pub filter: QuickFilter,
    pub view: super::workspace::Options,
    pub pins: HashSet<ProcessKey>,
    pub pins_only: bool,
    pub column_search: String,
    pub top_on_query: Option<String>,
    pub menu_field: Option<(ProcessKey, Field)>,
    pub followed: u64,
    pub pressed: Option<ProcessKey>,
    pub columns: Vec<Field>,
    pub sort: Field,
    pub descending: bool,
    pub grouped: bool,
    pub closed: [bool; 3],
    search_closed: [bool; 3],
    expanded: HashSet<ProcessKey>,
    cache: Option<CachedListing>,
    pub scroll_selected: bool,
    pub inspector: Option<(ProcessKey, bool)>,
    pub cpu_view: super::resources::CpuView,
}

impl TableState {
    pub fn standard_columns(details: bool) -> &'static [Field] {
        if details {
            &[
                Field::Name,
                Field::Pid,
                Field::User,
                Field::Cpu,
                Field::Memory,
                Field::Description,
            ]
        } else {
            &[
                Field::Name,
                Field::Status,
                Field::Cpu,
                Field::Memory,
                Field::Gpu,
                Field::GpuDedicated,
                Field::Disk,
                Field::Network,
            ]
        }
    }
    pub fn new(details: bool) -> Self {
        let columns = Self::standard_columns(details).to_vec();
        Self {
            branch: None,
            parsed: Default::default(),
            analysis: Default::default(),
            filter: QuickFilter::All,
            view: Default::default(),
            pins: Default::default(),
            pins_only: false,
            column_search: String::new(),
            top_on_query: None,
            menu_field: None,
            followed: 0,
            pressed: None,
            columns,
            sort: if details { Field::Name } else { Field::Cpu },
            descending: !details,
            grouped: false,
            closed: [false; 3],
            search_closed: [false; 3],
            expanded: HashSet::new(),
            cache: None,
            scroll_selected: false,
            inspector: None,
            cpu_view: Default::default(),
        }
    }

    pub fn is_expanded(&self, key: ProcessKey) -> bool {
        self.expanded.contains(&key)
    }
    pub fn set_branch(&mut self, root: Option<&Record>) {
        self.branch = root.filter(|r| Branch::available(r.key)).map(|r| Branch {
            key: r.key,
            name: r.name.clone(),
            snapshot: None,
            members: Vec::new(),
        });
        self.top_on_query = None;
        self.cache = None;
    }
    pub fn toggle_pin(&mut self, key: ProcessKey) {
        if key.created_at.is_none() {
            return;
        }
        if !self.pins.remove(&key) {
            self.pins.insert(key);
        }
        self.cache = None;
    }
    pub fn only_pins(&mut self, on: bool) {
        self.pins_only = on;
        self.cache = None;
    }
    pub fn set_filter(&mut self, filter: QuickFilter) {
        self.filter = filter;
        self.search_closed = [false; 3];
        self.cache = None;
        self.top_on_query = None;
    }
    pub fn toggle_family(&mut self, key: ProcessKey) {
        if !self.expanded.remove(&key) {
            self.expanded.insert(key);
        }
        self.cache = None;
    }
    pub fn expand_all(&mut self, records: &[Record]) {
        self.expanded = records.iter().map(|r| r.key).collect();
        self.closed = [false; 3];
        self.search_closed = [false; 3];
        self.cache = None;
    }
    pub fn collapse_all(&mut self) {
        self.expanded.clear();
        self.closed = [true; 3];
        self.search_closed = [true; 3];
        self.cache = None;
    }
    pub fn listing(
        &mut self,
        records: &[Record],
        snapshot: u64,
        query: &str,
        details: bool,
    ) -> Rc<Listing> {
        if self.cache.as_ref().is_some_and(|c| c.query != query) {
            self.search_closed = [false; 3];
        }
        let key = ListingKey {
            snapshot,
            sort: self.sort,
            descending: self.descending,
            grouped: self.grouped,
            closed: self.sections(query),
            details,
        };
        if let Some(cached) = &self.cache
            && cached.key == key
            && cached.query == query
        {
            return Rc::clone(&cached.result);
        }
        if !records.is_empty() && (!self.pins.is_empty() || !self.expanded.is_empty()) {
            let live: HashSet<_> = records.iter().map(|r| r.key).collect();
            self.pins.retain(|k| live.contains(k));
            self.expanded.retain(|k| live.contains(k));
        }
        if let Some(b) = &mut self.branch
            && b.snapshot != Some(snapshot)
        {
            b.members = lineage::branch(records, b.key);
            b.snapshot = Some(snapshot);
        }
        if self.parsed.0 != query {
            self.parsed.0.clear();
            self.parsed.0.push_str(query);
            self.parsed.1 = super::query::Query::new(query);
        }
        let result = Rc::new(self.build_listing(
            records,
            query,
            &self.parsed.1,
            details,
            self.branch.as_ref().map(|b| b.members.as_slice()),
        ));
        self.cache = Some(CachedListing {
            key,
            query: query.to_owned(),
            result: Rc::clone(&result),
        });
        result
    }

    pub fn sort_by(&mut self, field: Field) {
        self.descending = if self.sort == field {
            !self.descending
        } else {
            field.metric()
        };
        self.sort = field;
    }
    pub fn sections(&self, query: &str) -> [bool; 3] {
        if query.trim().is_empty() && self.filter == QuickFilter::All {
            self.closed
        } else {
            self.search_closed
        }
    }
    pub fn toggle_section(&mut self, group: usize, query: &str) {
        let c = if query.trim().is_empty() && self.filter == QuickFilter::All {
            &mut self.closed
        } else {
            &mut self.search_closed
        };
        c[group] = !c[group];
    }

    fn compare(&self, a: &Record, b: &Record, ua: &Usage, ub: &Usage) -> Ordering {
        let ord = if self.sort.metric() || matches!(self.sort, Field::Threads | Field::Handles) {
            optional(
                ua.value(self.sort),
                ub.value(self.sort),
                |a, b| a.total_cmp(&b),
                self.descending,
            )
        } else {
            let field = self.sort;
            match field {
                Field::GpuEngine => optional(
                    ua.graphics.gpu.engine.as_deref(),
                    ub.graphics.gpu.engine.as_deref(),
                    |a, b| a.to_lowercase().cmp(&b.to_lowercase()),
                    self.descending,
                ),
                Field::Status => optional(
                    status_order(a, ua),
                    status_order(b, ub),
                    |a, b| a.cmp(&b),
                    self.descending,
                ),
                Field::Extra(i) => a.extra.compare_ordered(&b.extra, i, self.descending),
                Field::CpuTime => optional(
                    ua.ticks.value,
                    ub.ticks.value,
                    |a, b| a.cmp(&b),
                    self.descending,
                ),
                _ => {
                    let val = |r: &Record| match field {
                        Field::Pid => Some(r.key.pid),
                        Field::Session => Some(r.session),
                        Field::Parent => Some(r.parent),
                        Field::Priority => r.priority.and_then(|p| {
                            Some(match p {
                                0x40 => 0,
                                0x4000 => 1,
                                0x20 => 2,
                                0x8000 => 3,
                                0x80 => 4,
                                0x100 => 5,
                                _ => return None,
                            })
                        }),
                        _ => None,
                    };
                    optional(val(a), val(b), |a, b| a.cmp(&b), self.descending)
                }
            }
        };
        ord.then_with(|| a.key.pid.cmp(&b.key.pid))
    }

    #[cfg(test)]
    pub fn list(&self, records: &[Record], query: &str, details: bool) -> Listing {
        let scope = self
            .branch
            .as_ref()
            .map(|b| lineage::branch(records, b.key));
        self.build_listing(
            records,
            query,
            &super::query::Query::new(query),
            details,
            scope.as_deref(),
        )
    }
    pub fn query_error(&self) -> Option<&str> {
        self.parsed.1.invalid_field()
    }

    fn build_listing(
        &self,
        records: &[Record],
        text: &str,
        query: &super::query::Query,
        details: bool,
        scope: Option<&[usize]>,
    ) -> Listing {
        let closed = self.sections(text);
        let pid = query.exact_pid();
        let empty = query.empty();
        let matches = |r: &Record| {
            self.filter.matches(r)
                && (!self.pins_only || self.pins.contains(&r.key))
                && (empty || pid.map_or_else(|| query.matches(r), |p| p == r.key.pid))
        };
        let mut total = 0;
        let indices: Vec<_> = if let Some(members) = scope {
            // Resolve ancestry before search: a nonmatching parent must not hide its child.
            total = members.len();
            members
                .iter()
                .copied()
                .filter(|&i| matches(&records[i]))
                .collect()
        } else {
            records
                .iter()
                .enumerate()
                .filter_map(|(i, r)| {
                    if !details && r.key.pid == 0 {
                        return None;
                    }
                    total += 1;
                    matches(r).then_some(i)
                })
                .collect()
        };
        let matched = indices.len();
        if matched == 0 {
            return Listing::new(records, Vec::new(), Vec::new(), total);
        }
        let row = |i: usize| &records[indices[i]];
        let text_sort = matches!(
            self.sort,
            Field::Name | Field::User | Field::Path | Field::Description | Field::Publisher
        );
        // Normalize each key once per snapshot or sort, rather than once for both operands
        // of every comparison. Keep case-insensitive Unicode ordering and PID tie breaks.
        let keys = text_sort.then(|| {
            indices
                .iter()
                .map(|&i| {
                    sort_text(&records[i], self.sort, details).map(|s| {
                        if s.is_ascii() && !s.bytes().any(|b| b.is_ascii_uppercase()) {
                            std::borrow::Cow::Borrowed(s)
                        } else {
                            std::borrow::Cow::Owned(s.to_lowercase())
                        }
                    })
                })
                .collect::<Vec<_>>()
        });
        let text_order = |a: usize, b: usize| {
            keys.as_ref().map(|keys| {
                optional(
                    keys[a].as_deref(),
                    keys[b].as_deref(),
                    str::cmp,
                    self.descending,
                )
                .then_with(|| row(a).key.pid.cmp(&row(b).key.pid))
            })
        };
        // A flat text sort needs no Usage values during sorting. Materialize them once
        // when producing the final rows. Other sorts work against compact matched indices.
        let mut numbers = (self.sort.metric()
            || matches!(self.sort, Field::Threads | Field::Handles))
        .then(|| {
            indices
                .iter()
                .map(|&i| self.sort.read_number(&records[i]))
                .collect::<Vec<_>>()
        });
        let number_order = |a: usize, b: usize, values: &[Option<f64>]| {
            optional(
                values[a],
                values[b],
                |x, y| x.total_cmp(&y),
                self.descending,
            )
            .then_with(|| row(a).key.pid.cmp(&row(b).key.pid))
        };
        let individual: Vec<_> = if text_sort || numbers.is_some() {
            Vec::new()
        } else {
            indices
                .iter()
                .map(|&i| Usage::from_record(&records[i]))
                .collect()
        };
        let raw = |i: usize| {
            individual
                .get(i)
                .cloned()
                .unwrap_or_else(|| Usage::from_record(row(i)))
        };
        let compare = |a: usize, b: usize, nums: Option<&[Option<f64>]>| {
            nums.map(|n| number_order(a, b, n))
                .or_else(|| text_order(a, b))
                .unwrap_or_else(|| self.compare(row(a), row(b), &individual[a], &individual[b]))
        };
        if details {
            let mut order: Vec<_> = (0..matched).collect();
            order.sort_unstable_by(|&a, &b| compare(a, b, numbers.as_deref()));
            let entries = order
                .into_iter()
                .map(|i| Entry::Process {
                    index: indices[i],
                    count: 1,
                    child: false,
                    usage: raw(i),
                })
                .collect();
            return Listing::new(records, entries, indices, total);
        }

        struct Family {
            root: usize,
            children: Vec<usize>,
            usage: Usage,
        }
        let mut families = Vec::<Family>::new();
        let mut slot = vec![None; matched];
        let mut roots = Vec::new();
        for (i, root) in lineage::families(records, &indices).into_iter().enumerate() {
            if i == root {
                roots.push(i);
            } else {
                let f = slot[root].get_or_insert_with(|| {
                    let n = families.len();
                    families.push(Family {
                        root,
                        children: Vec::new(),
                        usage: raw(root),
                    });
                    n
                });
                let family = &mut families[*f];
                family.children.push(i);
                family.usage.add(row(i));
            }
        }
        for f in &mut families {
            let all = std::iter::once(&f.root)
                .chain(&f.children)
                .map(|&i| row(i).graphics.as_ref());
            f.usage.graphics = Arc::new(ProcessAccelerators::combined(all));
            if let Some(n) = &mut numbers {
                n[f.root] = f.usage.value(self.sort);
            }
        }
        let aggregate = |i: usize| slot[i].map_or_else(|| &individual[i], |n| &families[n].usage);
        roots.sort_unstable_by(|&a, &b| {
            numbers
                .as_deref()
                .map(|n| number_order(a, b, n))
                .or_else(|| text_order(a, b))
                .unwrap_or_else(|| self.compare(row(a), row(b), aggregate(a), aggregate(b)))
        });
        let expanded_rows = if self.expanded.is_empty() {
            0
        } else {
            families
                .iter()
                .filter(|f| self.expanded.contains(&row(f.root).key))
                .map(|f| f.children.len())
                .sum()
        };
        let mut entries =
            Vec::with_capacity(roots.len() + expanded_rows + if self.grouped { 3 } else { 0 });
        for (group, &is_closed) in closed
            .iter()
            .enumerate()
            .take(if self.grouped { 3 } else { 1 })
        {
            let in_group = |r: &&usize| !self.grouped || group_index(row(**r).group) == group;
            if self.grouped {
                let root_count = roots.iter().filter(in_group).count();
                if root_count == 0 {
                    continue;
                }
                entries.push(Entry::Section(group, root_count));
                if is_closed {
                    continue;
                }
            }
            for &root in roots.iter().filter(in_group) {
                let family = slot[root].map(|n| &mut families[n]);
                let expanded = self.expanded.contains(&row(root).key);
                let (count, usage) = if let Some(f) = family.as_ref() {
                    (
                        f.usage.members,
                        if expanded {
                            Usage {
                                status: f.usage.status,
                                ..raw(root)
                            }
                        } else {
                            f.usage.clone()
                        },
                    )
                } else {
                    (1, raw(root))
                };
                entries.push(Entry::Process {
                    index: indices[root],
                    count,
                    child: false,
                    usage,
                });
                if expanded && let Some(f) = family {
                    // Expanded rows show each process once with its own usage.
                    f.children
                        .sort_unstable_by(|&a, &b| compare(a, b, numbers.as_deref()));
                    entries.extend(f.children.iter().map(|&i| Entry::Process {
                        index: indices[i],
                        count: 1,
                        child: true,
                        usage: raw(i),
                    }));
                }
            }
        }
        let mut listing = Listing::new(records, entries, indices, total);
        for f in families {
            let root = listing.source[f.root];
            let mut keys: Vec<_> = std::iter::once(f.root)
                .chain(f.children)
                .map(|i| records[listing.source[i]].key)
                .collect();
            keys.sort_unstable_by_key(|k| (k.pid, k.created_at));
            listing.family_keys.insert(root, keys);
            listing.families.insert(root, f.usage);
        }
        listing
    }
}

#[cfg(test)]
pub(super) mod tests;
