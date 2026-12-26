mod changes;
mod impact;
mod packaged;
mod target;
pub use changes::{Removal, backup_directory, remove, restore};
pub use impact::Impact;
pub use target::Target;

pub fn open_settings() -> std::io::Result<()> {
    let _com = target::Com::init();
    use windows_sys::{
        Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
        core::w,
    };
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            w!("open"),
            w!("ms-settings:startupapps"),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    } as isize;
    if result > 32 {
        Ok(())
    } else {
        Err(std::io::Error::other(crate::i18n::fmt_tr(
            "Не удалось открыть параметры автозагрузки (код {0}).",
            &[result.to_string()],
        )))
    }
}

use super::from_pcwstr;
use std::{
    ffi::{OsStr, OsString},
    fs, io,
    path::{Path, PathBuf},
    ptr,
    time::{SystemTime, UNIX_EPOCH},
};
use windows_sys::{
    Win32::{
        System::Com::CoTaskMemFree,
        UI::Shell::{FOLDERID_CommonStartup, FOLDERID_Startup, SHGetKnownFolderPath},
    },
    core::GUID,
};
use winreg::types::FromRegValue;
use winreg::{RegKey, RegValue, enums::*};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Source {
    UserRun,
    MachineRun,
    MachineRun32,
    UserFolder,
    CommonFolder,
    Packaged,
}

impl Source {
    fn root(self) -> RegKey {
        RegKey::predef(match self {
            Self::UserRun | Self::UserFolder => HKEY_CURRENT_USER,
            _ => HKEY_LOCAL_MACHINE,
        })
    }
    fn approved(self) -> String {
        let section = match self {
            Self::UserRun | Self::MachineRun => "Run",
            Self::MachineRun32 => "Run32",
            _ => "StartupFolder",
        };
        format!(r"{APPROVED}\{section}")
    }
    fn flag(self) -> u32 {
        if self == Self::MachineRun32 {
            KEY_WOW64_32KEY
        } else {
            KEY_WOW64_64KEY
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    source: Source,
    key: OsString,
    pub name: String,
    pub publisher: String,
    pub command: String,
    pub enabled: Option<bool>,
    pub impact: Option<Impact>,
    pub disabled_at: Option<String>,
    pub target: Target,
    pub policy: bool,
    stamp: Option<(u64, SystemTime)>,
}

impl Entry {
    pub fn origin(&self) -> &'static str {
        match self.source {
            Source::UserRun => "Реестр · пользователь",
            Source::MachineRun => "Реестр · компьютер",
            Source::MachineRun32 => "Реестр · компьютер (32 бита)",
            Source::UserFolder => "Папка · пользователь",
            Source::CommonFolder => "Папка · все пользователи",
            Source::Packaged => "Пакет приложения",
        }
    }
    pub fn same_key(&self, other: &Self) -> bool {
        self.source == other.source && self.key.eq_ignore_ascii_case(&other.key)
    }
    pub fn uses_windows_settings(&self) -> bool {
        self.source == Source::Packaged
    }
    pub fn removable(&self) -> bool {
        self.source == Source::UserRun
            || (self.source == Source::UserFolder
                && Path::new(&self.key)
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("lnk")))
    }
    pub fn personal(&self) -> bool {
        matches!(self.source, Source::UserRun | Source::UserFolder)
    }
    pub fn category(&self) -> &'static str {
        match self.source {
            Source::Packaged => "Пакеты",
            Source::CommonFolder | Source::UserFolder => "Папки",
            _ => "Реестр",
        }
    }
    pub fn state_label(&self) -> &'static str {
        match self.enabled {
            Some(true) => "Включено",
            Some(false) => "Отключено",
            None => "Неизвестно",
        }
    }
    pub fn registration(&self) -> String {
        match self.source {
            Source::UserRun | Source::MachineRun | Source::MachineRun32 => format!(
                r"{}\{} → {}",
                if self.source == Source::UserRun {
                    "HKCU"
                } else {
                    "HKLM"
                },
                if self.source == Source::MachineRun32 {
                    r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run"
                } else {
                    RUN
                },
                self.key.to_string_lossy()
            ),
            Source::Packaged => self.key.to_string_lossy().into_owned(),
            _ => self.command.clone(),
        }
    }
    pub fn summary(&self) -> String {
        format!(
            "{}\r\nСостояние: {}\r\nИсточник: {}\r\nРегистрация: {}\r\nКоманда: {}\r\nИздатель: {}",
            self.name,
            self.state_label(),
            self.origin(),
            self.registration(),
            self.command,
            if self.publisher.is_empty() {
                "—"
            } else {
                &self.publisher
            }
        )
    }
    pub fn item_path(&self) -> Option<&str> {
        self.target.file.as_deref().or_else(|| {
            matches!(self.source, Source::UserFolder | Source::CommonFolder)
                .then_some(&self.command)
        })
    }
    pub fn shortcut_path(&self) -> Option<&str> {
        (matches!(self.source, Source::UserFolder | Source::CommonFolder)
            && Path::new(&self.key)
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("lnk")))
        .then_some(&self.command)
    }
}

fn decode(raw: &RegValue<'_>) -> Option<bool> {
    if raw.vtype != REG_BINARY || raw.bytes.len() < 12 {
        return None;
    }
    match u32::from_le_bytes(raw.bytes[..4].try_into().ok()?) {
        2 | 6 => Some(true),
        3 | 7 => Some(false),
        _ => None,
    }
}

fn approval(source: Source, name: &OsStr) -> io::Result<(Option<bool>, Option<String>)> {
    let result = source
        .root()
        .open_subkey_with_flags(source.approved(), KEY_QUERY_VALUE | KEY_WOW64_64KEY)
        .and_then(|key| key.get_raw_value(name));
    match result {
        Ok(raw) => {
            let state = decode(&raw);
            let at = if state == Some(false) {
                raw.bytes.get(4..12).and_then(|b| {
                    crate::format_file_time(u64::from_le_bytes(b.try_into().ok()?), true)
                })
            } else {
                None
            };
            Ok((state, at))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok((Some(true), None)),
        Err(e) => Err(e),
    }
}

fn folder(source: Source) -> io::Result<PathBuf> {
    let id: &GUID = if source == Source::UserFolder {
        &FOLDERID_Startup
    } else {
        &FOLDERID_CommonStartup
    };
    let mut raw = ptr::null_mut();
    let hr = unsafe { SHGetKnownFolderPath(id, 0, ptr::null_mut(), &mut raw) };
    if hr < 0 {
        return Err(io::Error::from_raw_os_error(hr));
    }
    let path = unsafe { from_pcwstr(raw) };
    unsafe {
        CoTaskMemFree(raw.cast());
    }
    Ok(PathBuf::from(path))
}

fn append_run(rows: &mut Vec<Entry>, source: Source) -> io::Result<()> {
    let key = source
        .root()
        .open_subkey_with_flags(RUN, KEY_QUERY_VALUE | source.flag())?;
    for value in key.enum_values_os_string() {
        let (name, value) = value?;
        if name.is_empty() || !matches!(value.vtype, REG_SZ | REG_EXPAND_SZ) {
            continue;
        }
        let command = String::from_reg_value(&value)?;
        let (enabled, disabled_at) = approval(source, &name).unwrap_or_default();
        rows.push(Entry {
            source,
            publisher: String::new(),
            impact: None,
            enabled,
            disabled_at,
            target: Default::default(),
            policy: false,
            stamp: None,
            name: name.to_string_lossy().into_owned(),
            key: name,
            command,
        });
    }
    Ok(())
}

fn append_folder(rows: &mut Vec<Entry>, source: Source) -> io::Result<()> {
    for item in fs::read_dir(folder(source)?)? {
        let item = item?;
        let name = item.file_name();
        if item.file_type()?.is_dir() || name.eq_ignore_ascii_case("desktop.ini") {
            continue;
        }
        let display = Path::new(&name)
            .file_stem()
            .unwrap_or(&name)
            .to_string_lossy()
            .into_owned();
        let (enabled, disabled_at) = approval(source, &name).unwrap_or_default();
        rows.push(Entry {
            source,
            publisher: String::new(),
            impact: None,
            enabled,
            disabled_at,
            target: Default::default(),
            policy: false,
            stamp: item
                .metadata()
                .ok()
                .and_then(|m| Some((m.len(), m.modified().ok()?))),
            name: display,
            command: item.path().display().to_string(),
            key: name,
        });
    }
    Ok(())
}

#[derive(Default)]
pub struct Inventory {
    pub entries: Vec<Entry>,
    pub issues: Vec<String>,
}
pub fn inventory() -> Inventory {
    let _com = target::Com::init();
    let mut issues = Vec::new();
    let mut rows = Vec::new();
    for source in [
        Source::UserRun,
        Source::MachineRun,
        Source::MachineRun32,
        Source::UserFolder,
        Source::CommonFolder,
    ] {
        let result = match source {
            Source::UserFolder | Source::CommonFolder => append_folder(&mut rows, source),
            _ => append_run(&mut rows, source),
        };
        if let Err(e) = result
            && e.kind() != io::ErrorKind::NotFound
        {
            issues.push(format!(
                "{}: {e}",
                match source {
                    Source::UserRun => "Реестр пользователя",
                    Source::MachineRun => "Реестр компьютера",
                    Source::MachineRun32 => "Реестр (32 бита)",
                    Source::UserFolder => "Личная папка",
                    _ => "Общая папка",
                }
            ));
        }
    }
    if let Err(e) = packaged::append(&mut rows)
        && e.kind() != io::ErrorKind::NotFound
    {
        issues.push(crate::i18n::fmt_tr(
            "Пакеты приложений: {0}",
            &[e.to_string()],
        ));
    }
    for row in &mut rows {
        row.target = Target::read(&row.command, row.source);
        if row.publisher.is_empty()
            && row.target.present == Some(true)
            && let Some(exe) = &row.target.file
        {
            row.publisher = crate::details::version(exe).1;
        }
    }
    impact::apply(&mut rows);
    rows.sort_by_cached_key(|row| row.name.to_lowercase());
    Inventory {
        entries: rows,
        issues,
    }
}
pub fn list() -> io::Result<Vec<Entry>> {
    let inventory = inventory();
    if inventory.entries.is_empty() && !inventory.issues.is_empty() {
        Err(io::Error::other(inventory.issues.join("\n")))
    } else {
        Ok(inventory.entries)
    }
}

pub fn last_bios_ms() -> Option<u32> {
    RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(r"SYSTEM\CurrentControlSet\Control\Session Manager\Power")
        .ok()?
        .get_value("FwPOSTTime")
        .ok()
        .filter(|ms| *ms > 0)
}

fn approval_value(
    previous: Option<&RegValue<'_>>,
    enabled: bool,
    ticks: u64,
) -> io::Result<RegValue<'static>> {
    let mut bytes = match previous {
        Some(raw) if decode(raw).is_some() => raw.bytes.to_vec(),
        Some(_) => {
            return Err(io::Error::other(
                "Неизвестный формат параметра автозагрузки Windows.",
            ));
        }
        None => vec![0; 12],
    };
    let base: u32 = if bytes[0] & 4 != 0 { 6 } else { 2 };
    let state = base + u32::from(!enabled);
    bytes[..4].copy_from_slice(&state.to_le_bytes());
    bytes[4..12].copy_from_slice(&(if enabled { 0 } else { ticks }).to_le_bytes());
    Ok(RegValue {
        vtype: REG_BINARY,
        bytes: bytes.into(),
    })
}

pub fn toggle(entry: &Entry, enabled: bool) -> io::Result<()> {
    if entry.uses_windows_settings() {
        return Err(io::Error::other(
            "Параметры Windows управляют задачами автозагрузки других пакетов.",
        ));
    }
    // Re-read the registration; a refreshed row may have the same name and a new command.
    changes::validate(entry)?;
    if entry.enabled.is_none() {
        return Err(io::Error::other("Состояние записи неизвестно."));
    }
    let (key, _) = entry.source.root().create_subkey_with_flags(
        entry.source.approved(),
        KEY_QUERY_VALUE | KEY_SET_VALUE | KEY_WOW64_64KEY,
    )?;
    set_approval(&key, &entry.key, entry.enabled, enabled)
}
fn set_approval(
    key: &RegKey,
    name: &OsStr,
    expected: Option<bool>,
    enabled: bool,
) -> io::Result<()> {
    let previous = match key.get_raw_value(name) {
        Ok(value) => Some(value),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    let actual = previous.as_ref().map_or(Some(true), decode);
    if actual != expected {
        return Err(io::Error::other(
            "Состояние изменилось в другой программе. Обновите список.",
        ));
    }
    if actual == Some(enabled) {
        return Ok(());
    }
    let ticks = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_nanos()
        / 100
        + 116_444_736_000_000_000;
    let raw = approval_value(previous.as_ref(), enabled, ticks as u64)?;
    key.set_raw_value(name, &raw)?;
    if decode(&key.get_raw_value(name)?) != Some(enabled) {
        return Err(io::Error::other(
            "Windows не подтвердила изменение автозагрузки.",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn changes_only_known_approval_layout_and_preserves_extra_fields() {
        let mut raw = vec![0; 15];
        raw[0] = 6;
        raw[14] = 42;
        let enabled = RegValue {
            vtype: REG_BINARY,
            bytes: raw.into(),
        };
        let disabled = approval_value(Some(&enabled), false, 123).unwrap();
        assert_eq!(decode(&disabled), Some(false));
        assert_eq!(disabled.bytes[0], 7);
        assert_eq!(disabled.bytes[14], 42);
        assert_eq!(&disabled.bytes[4..12], &123u64.to_le_bytes());
        assert_eq!(
            approval_value(Some(&disabled), true, 124).unwrap().bytes,
            enabled.bytes
        );
        let unknown = RegValue {
            vtype: REG_BINARY,
            bytes: vec![42; 12].into(),
        };
        assert!(approval_value(Some(&unknown), false, 123).is_err());
    }
    #[test]
    fn reads_local_startup_registrations() {
        let _ = list().unwrap();
    }
}
