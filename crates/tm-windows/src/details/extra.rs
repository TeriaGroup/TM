use std::{
    cmp::Ordering,
    os::windows::io::{AsRawHandle, OwnedHandle},
};
use windows_sys::Win32::{
    Foundation::{FILETIME, GetLastError, HANDLE, SetLastError},
    Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation},
    System::{
        ProcessStatus::{
            K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX, PROCESS_MEMORY_COUNTERS_EX2,
        },
        SystemInformation::*,
        Threading::*,
    },
};

#[derive(Clone, Debug, Default)]
pub struct Extra {
    pub base_priority: Option<i32>,
    pub working_set: Option<u64>,
    pub private_working_set: Option<u64>,
    pub virtualization: Option<bool>,
    virtualization_disallowed: bool,
    architecture: Option<u16>,
    elevated: Option<bool>,
    gdi: Option<u32>,
    user_objects: Option<u32>,
    memory: Option<Memory>,
    io: Option<Io>,
    times: Option<(u64, u64)>,
}

#[derive(Clone, Debug)]
struct Memory {
    peak: u64,
    commit: u64,
    peak_commit: u64,
    faults: u32,
    paged: u64,
    nonpaged: u64,
}
#[derive(Clone, Debug)]
struct Io {
    read: u64,
    write: u64,
    other: u64,
    read_bytes: u64,
    write_bytes: u64,
    other_bytes: u64,
}

#[derive(Eq, Ord, PartialEq, PartialOrd)]
enum Value {
    Text(&'static str),
    Count(u64),
    Bytes(u64),
    Time(u64),
}
impl Value {
    fn display(self) -> String {
        match self {
            Value::Text(text) => text.into(),
            Value::Count(value) => value.to_string(),
            Value::Bytes(value) => format!("{} КиБ", value / 1024),
            Value::Time(ticks) => {
                let ms = ticks / 10_000;
                format!(
                    "{}:{:02}:{:02},{:03}",
                    ms / 3_600_000,
                    ms / 60_000 % 60,
                    ms / 1000 % 60,
                    ms % 1000
                )
            }
        }
    }
}

impl Extra {
    pub(super) fn io_counts(&self) -> Option<super::activity::Counts> {
        let v = self.io.as_ref()?;
        Some(super::activity::Counts {
            read: v.read_bytes,
            write: v.write_bytes,
            reads: v.read,
            writes: v.write,
        })
    }
    pub(super) fn use_snapshot(&mut self, s: &super::system::Stats) {
        self.private_working_set = s.private_ws.or(self.private_working_set);
        self.working_set = Some(s.working_set);
        self.memory = Some(Memory {
            peak: s.peak_ws,
            commit: s.commit,
            peak_commit: s.peak_commit,
            faults: s.faults,
            paged: s.paged,
            nonpaged: s.nonpaged,
        });
        if let Some(times) = s.kernel.zip(s.user) {
            self.times = Some(times);
        }
    }
    pub fn private_commit(&self) -> Option<u64> {
        self.memory.as_ref().map(|m| m.commit)
    }
    pub const COLUMNS: &[&str] = &[
        "Архитектура",
        "Повышенные права",
        "Объекты GDI",
        "Объекты USER",
        "Пиковый рабочий набор",
        "Частный рабочий набор",
        "Выделенная память",
        "Пик выделенной памяти",
        "Ошибки страниц",
        "Выгружаемый пул",
        "Невыгружаемый пул",
        "Время в ядре",
        "Время пользователя",
        "Операции чтения",
        "Операции записи",
        "Прочие операции ввода-вывода",
        "Байт при чтении",
        "Байт при записи",
        "Байт в прочих операциях",
        "Базовый приоритет",
        "Рабочий набор (всего)",
        "Виртуализация UAC",
    ];

    fn value(&self, index: usize) -> Option<Value> {
        Some(match index {
            0 => Value::Text(match self.architecture? {
                IMAGE_FILE_MACHINE_AMD64 => "x64",
                IMAGE_FILE_MACHINE_I386 => "x86",
                IMAGE_FILE_MACHINE_ARM64 => "ARM64",
                IMAGE_FILE_MACHINE_ARM | IMAGE_FILE_MACHINE_ARMNT => "ARM",
                0xA641 => "ARM64EC",
                0xA64E => "ARM64X",
                IMAGE_FILE_MACHINE_IA64 => "IA-64",
                _ => "Другая",
            }),
            1 => Value::Text(if self.elevated? { "Да" } else { "Нет" }),
            2 => Value::Count(self.gdi?.into()),
            3 => Value::Count(self.user_objects?.into()),
            4 => Value::Bytes(self.memory.as_ref()?.peak),
            5 => Value::Bytes(self.private_working_set?),
            6 => Value::Bytes(self.memory.as_ref()?.commit),
            7 => Value::Bytes(self.memory.as_ref()?.peak_commit),
            8 => Value::Count(self.memory.as_ref()?.faults.into()),
            9 => Value::Bytes(self.memory.as_ref()?.paged),
            10 => Value::Bytes(self.memory.as_ref()?.nonpaged),
            11 => Value::Time(self.times?.0),
            12 => Value::Time(self.times?.1),
            13 => Value::Count(self.io.as_ref()?.read),
            14 => Value::Count(self.io.as_ref()?.write),
            15 => Value::Count(self.io.as_ref()?.other),
            16 => Value::Count(self.io.as_ref()?.read_bytes),
            17 => Value::Count(self.io.as_ref()?.write_bytes),
            18 => Value::Count(self.io.as_ref()?.other_bytes),
            19 => Value::Count(self.base_priority?.try_into().ok()?),
            20 => Value::Bytes(self.working_set?),
            21 if self.virtualization_disallowed => Value::Text("Не разрешена"),
            21 => Value::Text(if self.virtualization? {
                "Включена"
            } else {
                "Отключена"
            }),
            _ => return None,
        })
    }
    pub fn available(&self, index: usize) -> bool {
        self.value(index).is_some()
    }
    /// Raw counter, in bytes, items or 100 ns ticks as appropriate. Never parse display text.
    pub fn counter(&self, index: usize) -> Option<u64> {
        match self.value(index)? {
            Value::Count(v) | Value::Bytes(v) | Value::Time(v) => Some(v),
            Value::Text(_) => None,
        }
    }
    pub fn category(&self, index: usize) -> Option<&'static str> {
        match self.value(index)? {
            Value::Text(v) => Some(v),
            _ => None,
        }
    }
    pub fn cell(&self, index: usize) -> String {
        self.value(index)
            .map(Value::display)
            .unwrap_or_else(|| "—".into())
    }
    pub fn compare(&self, other: &Self, index: usize) -> Ordering {
        self.compare_ordered(other, index, false)
    }
    pub fn compare_ordered(&self, other: &Self, index: usize, descending: bool) -> Ordering {
        match (self.value(index), other.value(index)) {
            (Some(a), Some(b)) => {
                if descending {
                    b.cmp(&a)
                } else {
                    a.cmp(&b)
                }
            }
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => Ordering::Equal,
        }
    }
}
fn gui_count(handle: HANDLE, kind: GET_GUI_RESOURCES_FLAGS) -> Option<u32> {
    unsafe {
        // A console process can legitimately own zero GUI objects.
        SetLastError(0);
        let count = GetGuiResources(handle, kind);
        (count != 0 || GetLastError() == 0).then_some(count)
    }
}
fn elevation(token: &OwnedHandle) -> Option<bool> {
    let mut info = TOKEN_ELEVATION::default();
    let mut bytes = 0;
    let result = unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenElevation,
            (&mut info as *mut TOKEN_ELEVATION).cast(),
            size_of_val(&info) as u32,
            &mut bytes,
        )
    };
    (result != 0).then_some(info.TokenIsElevated != 0)
}
fn fill_memory(extra: &mut Extra, handle: HANDLE) {
    let mut mem = PROCESS_MEMORY_COUNTERS_EX2::default();
    let mut extended = true;
    mem.cb = size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32;
    if unsafe {
        K32GetProcessMemoryInfo(
            handle,
            (&mut mem as *mut PROCESS_MEMORY_COUNTERS_EX2).cast(),
            mem.cb,
        )
    } == 0
    {
        // Older Windows builds accept EX, the common prefix of EX2.
        extended = false;
        mem.cb = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        if unsafe {
            K32GetProcessMemoryInfo(
                handle,
                (&mut mem as *mut PROCESS_MEMORY_COUNTERS_EX2).cast(),
                mem.cb,
            )
        } == 0
        {
            return;
        }
    }
    extra.working_set = Some(mem.WorkingSetSize as u64);
    extra.private_working_set = extended.then_some(mem.PrivateWorkingSetSize as u64);
    extra.memory = Some(Memory {
        peak: mem.PeakWorkingSetSize as u64,
        commit: mem.PrivateUsage as u64,
        peak_commit: mem.PeakPagefileUsage as u64,
        faults: mem.PageFaultCount,
        paged: mem.QuotaPagedPoolUsage as u64,
        nonpaged: mem.QuotaNonPagedPoolUsage as u64,
    });
}

pub(super) fn collect(handle: &OwnedHandle) -> Extra {
    let token = super::virtualization::open_token(handle, TOKEN_QUERY).ok();
    let virtualization = token
        .as_ref()
        .and_then(|t| super::virtualization::state(t).ok());
    let handle = handle.as_raw_handle();
    let mut process_machine = 0;
    let mut native_machine = 0;
    let ok = unsafe { IsWow64Process2(handle, &mut process_machine, &mut native_machine) } != 0;
    let mut extra = Extra {
        architecture: ok.then_some(if process_machine == IMAGE_FILE_MACHINE_UNKNOWN {
            native_machine
        } else {
            process_machine
        }),
        elevated: token.as_ref().and_then(elevation),
        virtualization: virtualization.flatten(),
        virtualization_disallowed: virtualization == Some(None),
        gdi: gui_count(handle, GR_GDIOBJECTS),
        user_objects: gui_count(handle, GR_USEROBJECTS),
        ..Extra::default()
    };
    fill_memory(&mut extra, handle);
    let mut io = IO_COUNTERS::default();
    if unsafe { GetProcessIoCounters(handle, &mut io) } != 0 {
        extra.io = Some(Io {
            read: io.ReadOperationCount,
            write: io.WriteOperationCount,
            other: io.OtherOperationCount,
            read_bytes: io.ReadTransferCount,
            write_bytes: io.WriteTransferCount,
            other_bytes: io.OtherTransferCount,
        });
    }
    let (mut created, mut exited, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    if unsafe { GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user) } != 0 {
        extra.times = Some((crate::ticks(kernel), crate::ticks(user)));
    }
    extra
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn raw_diagnostic_counters_preserve_integer_units_and_do_not_confuse_categories() {
        let x = Extra {
            gdi: Some(2),
            user_objects: Some(3),
            private_working_set: Some(5),
            base_priority: Some(19),
            working_set: Some(20),
            memory: Some(Memory {
                peak: 4,
                commit: 6,
                peak_commit: 7,
                faults: 8,
                paged: 9,
                nonpaged: 10,
            }),
            times: Some((11, 12)),
            io: Some(Io {
                read: 13,
                write: 14,
                other: 15,
                read_bytes: 16,
                write_bytes: 17,
                other_bytes: u64::MAX,
            }),
            elevated: Some(false),
            virtualization: Some(true),
            architecture: Some(IMAGE_FILE_MACHINE_AMD64),
            ..Default::default()
        };
        for index in 2..=20 {
            assert_eq!(
                x.counter(index),
                Some(if index == 18 { u64::MAX } else { index as u64 })
            );
            assert_eq!(x.category(index), None);
            assert_eq!(Extra::default().counter(index), None);
        }
        for (i, text) in [(0, "x64"), (1, "Нет"), (21, "Включена")] {
            assert_eq!(x.category(i), Some(text));
            assert_eq!(x.counter(i), None);
        }
    }
    #[test]
    fn reads_details_for_current_process() {
        let handle =
            crate::open_process(std::process::id(), PROCESS_QUERY_LIMITED_INFORMATION).unwrap();
        let extra = collect(&handle);
        for i in [0, 1, 2, 3, 4, 6, 8, 11, 12, 13, 14, 15, 16, 17, 18] {
            assert!(extra.available(i), "{}", Extra::COLUMNS[i]);
        }
        assert!(extra.working_set.unwrap() > 0);
        assert_eq!(extra.compare(&Extra::default(), 0), Ordering::Less);
        assert_eq!(
            extra.compare_ordered(&Extra::default(), 0, true),
            Ordering::Less
        );
    }
}
