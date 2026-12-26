use super::github::{Github, Installer, VERSION};
use std::{
    fs::{self, File},
    io,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};
use tempfile::{Builder, TempPath};
use tm_windows::i18n::fmt_tr;
use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;

pub(super) fn cache(installed: &Path) -> io::Result<PathBuf> {
    // The installed GUI can also run elevated. Never execute a package from
    // a user-writable cache with that token.
    if crate::instance::elevated() {
        return installed
            .parent()
            .map(Path::to_owned)
            .ok_or_else(|| io::Error::other("Нет каталога TM."));
    }
    let settings = crate::settings::Settings::path()?;
    Ok(settings.with_file_name("updates"))
}

pub(super) fn cleanup(dir: &Path) {
    let Ok(files) = fs::read_dir(dir) else { return };
    for entry in files.flatten() {
        let name = entry.file_name();
        let Some((source, nonce)) = name
            .to_str()
            .and_then(|s| s.strip_prefix("TM-Update-"))
            .and_then(|s| s.strip_suffix(".exe"))
            .and_then(|s| s.split_once('_'))
        else {
            continue;
        };
        if semver::Version::parse(source).is_err()
            || nonce.len() != 12
            || !nonce.bytes().all(|b| b.is_ascii_alphanumeric())
        {
            continue;
        }
        let stale = entry
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > Duration::from_secs(86400));
        if source != VERSION || stale {
            let _ = fs::remove_file(entry.path());
        }
    }
}

pub(super) struct Pending {
    // Drop the lock before TempPath attempts to remove an unused download.
    _lock: File,
    path: TempPath,
    pub version: semver::Version,
}

impl Pending {
    pub fn download(api: &Github, release: Installer, dir: &Path) -> Result<Self, String> {
        fs::create_dir_all(dir)
            .map_err(|e| fmt_tr("Каталог обновлений недоступен: {0}", &[e.to_string()]))?;
        let mut file = Builder::new()
            .prefix(&format!("TM-Update-{VERSION}_"))
            .rand_bytes(12)
            .suffix(".exe")
            .tempfile_in(dir)
            .map_err(|e| fmt_tr("Не удалось создать файл: {0}", &[e.to_string()]))?;
        api.download(&release, file.as_file_mut())?;
        file.as_file().sync_all().map_err(|e| e.to_string())?;
        let path = file.into_temp_path();
        // Re-hash the actual file that CreateProcess will open. Keep this handle
        // until process creation; Windows denies both overwrites and renames.
        let mut lock = File::options()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(&path)
            .map_err(|e| e.to_string())?;
        release.verify(&mut lock).map_err(|e| e.to_string())?;
        if tm_windows::installation::setup_version(&path).as_deref()
            != Some(&release.version.to_string())
        {
            return Err(
                "Имя продукта или версия установщика не совпадают с релизом GitHub.".into(),
            );
        }
        Ok(Self {
            _lock: lock,
            path,
            version: release.version,
        })
    }
    pub fn launch(&mut self) -> io::Result<()> {
        let executable: &Path = self.path.as_ref();
        Command::new(executable)
            .args(["/install", "/passive", "/norestart"])
            .current_dir(
                executable
                    .parent()
                    .ok_or_else(|| io::Error::other("Нет каталога обновления."))?,
            )
            .spawn()?;
        // Burn can reopen its source after CreateProcess returns. The next
        // version removes our cache file after the update.
        self.path.disable_cleanup(true);
        Ok(())
    }
}
