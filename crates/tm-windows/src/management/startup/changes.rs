use super::*;
use std::{
    fs::OpenOptions,
    io::Write,
    os::windows::{ffi::OsStrExt, fs::MetadataExt},
};

fn changed() -> io::Error {
    io::Error::other(
        "Регистрация изменилась или исчезла. Обновите список и выберите запись заново.",
    )
}
fn folder_item(e: &Entry) -> io::Result<PathBuf> {
    if Path::new(&e.key).file_name() != Some(e.key.as_os_str()) {
        return Err(changed());
    }
    let path = folder(e.source)?.join(&e.key);
    if path != Path::new(&e.command) {
        return Err(changed());
    }
    Ok(path)
}
fn validate_run(key: &RegKey, e: &Entry) -> io::Result<RegValue<'static>> {
    let raw = key.get_raw_value(&e.key)?;
    if !matches!(raw.vtype, REG_SZ | REG_EXPAND_SZ) || String::from_reg_value(&raw)? != e.command {
        return Err(changed());
    }
    Ok(raw)
}
pub(super) fn validate(e: &Entry) -> io::Result<()> {
    match e.source {
        Source::Packaged => Err(io::Error::other("Этой задачей управляет Windows.")),
        Source::UserFolder | Source::CommonFolder => {
            let m = fs::symlink_metadata(folder_item(e)?)?;
            if e.stamp != Some((m.len(), m.modified()?)) {
                Err(changed())
            } else {
                Ok(())
            }
        }
        _ => validate_run(
            &e.source
                .root()
                .open_subkey_with_flags(RUN, KEY_QUERY_VALUE | e.source.flag())?,
            e,
        )
        .map(drop),
    }
}

#[derive(Clone)]
pub struct Removal {
    pub entry: Entry,
    pub backup: PathBuf,
    saved: Saved,
}
#[derive(Clone)]
enum Saved {
    Run { bytes: Vec<u8>, expand: bool },
    Shortcut(Vec<u8>),
}
pub fn backup_directory() -> io::Result<PathBuf> {
    let root = PathBuf::from(
        std::env::var_os("LOCALAPPDATA")
            .ok_or_else(|| io::Error::other("Нет каталога LocalAppData."))?,
    )
    .join("TM-TaskManager")
    .join("startup-backups");
    fs::create_dir_all(&root)?;
    Ok(root)
}
fn backup_folder(name: &str) -> io::Result<PathBuf> {
    let root = backup_directory()?;
    let name: String = name
        .chars()
        .filter(|c| !c.is_control() && !r#"<>:"/\|?*"#.contains(*c))
        .take(54)
        .collect();
    let dest = root.join(
        format!(
            "{}-{} {name}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(io::Error::other)?
                .as_nanos(),
            std::process::id()
        )
        .trim_end_matches([' ', '.']),
    );
    fs::create_dir(&dest)?;
    Ok(dest)
}
fn save_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut f = OpenOptions::new().write(true).create_new(true).open(path)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    drop(f);
    if bytes.is_empty() || fs::read(path)? != bytes {
        return Err(io::Error::other("Копия не прошла проверку."));
    }
    Ok(())
}
fn export_value(name: &OsStr, subkey: &str, raw: &RegValue<'_>) -> io::Result<Vec<u8>> {
    let name = name
        .to_str()
        .filter(|s| !s.contains(['\r', '\n', '\0']))
        .ok_or_else(|| io::Error::other("Имя нельзя сохранить в формате .reg."))?;
    let name = name.replace('\\', r"\\").replace('"', r#"\""#);
    let data = raw
        .bytes
        .chunks(24)
        .map(|chunk| {
            chunk
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<Vec<_>>()
                .join(",")
        })
        .collect::<Vec<_>>()
        .join(",\\\r\n  ");
    let text = format!(
        "\u{feff}Windows Registry Editor Version 5.00\r\n\r\n[HKEY_CURRENT_USER\\{subkey}]\r\n\"{name}\"=hex({}):{data}\r\n",
        if raw.vtype == REG_EXPAND_SZ { 2 } else { 1 }
    );
    Ok(text.encode_utf16().flat_map(u16::to_le_bytes).collect())
}
fn remove_run(key: &RegKey, subkey: &str, e: &Entry, backup: &Path) -> io::Result<Removal> {
    let before = validate_run(key, e)?;
    save_new(backup, &export_value(&e.key, subkey, &before)?)?;
    if key.get_raw_value(&e.key)? != before {
        return Err(changed());
    }
    key.delete_value(&e.key)?;
    match key.get_raw_value(&e.key) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        _ => {
            return Err(io::Error::other(crate::i18n::fmt_tr(
                "Удаление не подтверждено. Копия: {0}",
                &[backup.display().to_string()],
            )));
        }
    }
    Ok(Removal {
        entry: e.clone(),
        backup: backup.into(),
        saved: Saved::Run {
            expand: before.vtype == REG_EXPAND_SZ,
            bytes: before.bytes.into_owned(),
        },
    })
}
pub fn remove(e: &Entry) -> io::Result<Removal> {
    if !e.removable() {
        return Err(io::Error::other(
            "Убрать можно личную запись Run или личный ярлык. Для других записей доступно управление запуском.",
        ));
    }
    validate(e)?;
    if let Some(on) = e.enabled
        && approval(e.source, &e.key)?.0 != Some(on)
    {
        return Err(changed());
    }
    let dir = backup_folder(&e.name)?;
    if e.source == Source::UserRun {
        let key = e
            .source
            .root()
            .open_subkey_with_flags(RUN, KEY_QUERY_VALUE | KEY_SET_VALUE | e.source.flag())?;
        remove_run(&key, RUN, e, &dir.join("restore.reg"))
    } else {
        let path = folder_item(e)?;
        let backup = dir.join(&e.key);
        let data = remove_shortcut(&path, &backup)?;
        Ok(Removal {
            entry: e.clone(),
            backup,
            saved: Saved::Shortcut(data),
        })
    }
}
fn remove_shortcut(path: &Path, backup: &Path) -> io::Result<Vec<u8>> {
    let m = fs::symlink_metadata(path)?;
    if !m.is_file() || m.file_attributes() & 0x400 != 0 || m.len() > 4 * 1024 * 1024 {
        return Err(io::Error::other("Этот файл можно отключить без удаления."));
    }
    let bytes = fs::read(path)?;
    copy_shortcut(path, backup, &bytes)?;
    if fs::read(path)? != bytes {
        return Err(changed());
    }
    fs::remove_file(path)?;
    Ok(bytes)
}
/// Windows copies the shortcut as a file, retaining attributes and alternate
/// streams (including the zone identifier). Never replace an existing item.
fn copy_shortcut(from: &Path, to: &Path, expected: &[u8]) -> io::Result<()> {
    if expected.is_empty()
        || fs::symlink_metadata(from)?.file_attributes() & 0x400 != 0
        || fs::read(from)? != expected
    {
        return Err(changed());
    }
    let wide = |p: &Path| {
        p.as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<_>>()
    };
    if unsafe {
        windows_sys::Win32::Storage::FileSystem::CopyFileW(
            wide(from).as_ptr(),
            wide(to).as_ptr(),
            1,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    if fs::read(to)? != expected {
        return Err(io::Error::other("Копия ярлыка не прошла проверку."));
    }
    Ok(())
}
fn restore_run(key: &RegKey, name: &OsStr, bytes: &[u8], expand: bool) -> io::Result<()> {
    match key.get_raw_value(name) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "Уже существует запись с этим именем. Она не заменена.",
            ));
        }
    }
    let raw = RegValue {
        vtype: if expand { REG_EXPAND_SZ } else { REG_SZ },
        bytes: bytes.into(),
    };
    key.set_raw_value(name, &raw)?;
    if key.get_raw_value(name)? != raw {
        return Err(changed());
    }
    Ok(())
}
pub fn restore(r: &Removal) -> io::Result<()> {
    // Removing the registration never removes StartupApproved. If Windows or another
    // application has since changed that rule, do not silently restore a disabled app as on.
    if let Some(expected) = r.entry.enabled
        && approval(r.entry.source, &r.entry.key)?.0 != Some(expected)
    {
        return Err(io::Error::other(format!(
            "Правило запуска для этого имени изменилось. Запись не восстановлена. Копия: {}",
            r.backup.display()
        )));
    }
    match &r.saved {
        Saved::Run { bytes, expand } => {
            let key = RegKey::predef(HKEY_CURRENT_USER)
                .open_subkey_with_flags(RUN, KEY_QUERY_VALUE | KEY_SET_VALUE | KEY_WOW64_64KEY)?;
            restore_run(&key, &r.entry.key, bytes, *expand)
        }
        Saved::Shortcut(bytes) => copy_shortcut(&r.backup, &folder_item(&r.entry)?, bytes),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn isolated_registration_is_verified_backed_up_and_never_restored_over_a_replacement() {
        let root = RegKey::predef(HKEY_CURRENT_USER);
        let id = format!(
            "TM-Test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let sub = format!(r"Software\{id}");
        let (k, disp) = root.create_subkey(&sub).unwrap();
        assert_eq!(disp, REG_CREATED_NEW_KEY);
        let temp = std::env::temp_dir().join(&id);
        fs::create_dir(&temp).unwrap();
        struct Cleanup<'a>(&'a RegKey, String, PathBuf);
        impl Drop for Cleanup<'_> {
            fn drop(&mut self) {
                let _ = self.0.delete_subkey_all(&self.1);
                let _ = fs::remove_dir_all(&self.2);
            }
        }
        let _clean = Cleanup(&root, sub.clone(), temp.clone());
        let e = Entry {
            source: Source::UserRun,
            key: "test".into(),
            name: "Тест".into(),
            command: r#""C:\Example App.exe" a"#.into(),
            publisher: String::new(),
            target: Default::default(),
            impact: None,
            enabled: Some(true),
            stamp: None,
            policy: false,
            disabled_at: None,
        };
        k.set_value(&e.key, &e.command).unwrap();
        let (approval, _) = k.create_subkey("approval").unwrap();
        set_approval(&approval, &e.key, Some(true), false).unwrap();
        assert!(!decode(&approval.get_raw_value(&e.key).unwrap()).unwrap());
        assert!(set_approval(&approval, &e.key, Some(true), true).is_err());
        set_approval(&approval, &e.key, Some(false), true).unwrap();
        let before = k.get_raw_value(&e.key).unwrap();
        let r = remove_run(&k, &sub, &e, &temp.join("restore.reg")).unwrap();
        assert!(fs::read(&r.backup).unwrap().starts_with(&[0xff, 0xfe]));
        k.set_value(&e.key, &"other").unwrap();
        assert!(restore_run(&k, &e.key, &before.bytes, false).is_err());
        k.delete_value(&e.key).unwrap();
        restore_run(&k, &e.key, &before.bytes, false).unwrap();
        assert_eq!(k.get_raw_value(&e.key).unwrap(), before);
        let src = temp.join("item.lnk");
        let dst = temp.join("saved.lnk");
        fs::write(&src, b"fixture").unwrap();
        let original = remove_shortcut(&src, &dst).unwrap();
        assert!(!src.exists());
        copy_shortcut(&dst, &src, &original).unwrap();
        assert!(copy_shortcut(&dst, &src, &original).is_err());
    }
}
