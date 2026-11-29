//! Entry policy for the installed GUI. The shell alias and hotkey are owned by MSI.
use std::{
    ffi::OsString,
    io,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
};
use winreg::{
    RegKey,
    enums::{HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE},
};

const LAUNCH_KEY: &str = r"Software\TeriaGroup\TM";
const ALWAYS_ADMIN: &str = "AlwaysRunAsAdmin";

pub fn always_run_as_admin() -> io::Result<bool> {
    read_admin_preference(&RegKey::predef(HKEY_CURRENT_USER), LAUNCH_KEY)
}

pub fn set_always_run_as_admin(enabled: bool) -> io::Result<()> {
    write_admin_preference(&RegKey::predef(HKEY_CURRENT_USER), LAUNCH_KEY, enabled)
}

fn read_admin_preference(root: &RegKey, path: &str) -> io::Result<bool> {
    let value = root
        .open_subkey_with_flags(path, KEY_QUERY_VALUE)
        .and_then(|key| key.get_value::<u32, _>(ALWAYS_ADMIN));
    match value {
        Ok(value) => Ok(value != 0),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

fn write_admin_preference(root: &RegKey, path: &str, enabled: bool) -> io::Result<()> {
    let (key, _) = root.create_subkey_with_flags(path, KEY_SET_VALUE)?;
    key.set_value(ALWAYS_ADMIN, &u32::from(enabled))
}

pub(crate) fn program_files() -> Option<PathBuf> {
    use windows::Win32::{
        System::Com::CoTaskMemFree,
        UI::Shell::{FOLDERID_ProgramFiles, KF_FLAG_DEFAULT, SHGetKnownFolderPath},
    };
    unsafe {
        let folder = SHGetKnownFolderPath(&FOLDERID_ProgramFiles, KF_FLAG_DEFAULT, None).ok()?;
        let path = PathBuf::from(OsString::from_wide(folder.as_wide()));
        CoTaskMemFree(Some(folder.0.cast()));
        Some(path)
    }
}

const DESKTOP: &str = r"TM Task Manager\task-manager.exe";
fn installed_target(current: &Path, program_files: &Path) -> io::Result<Option<PathBuf>> {
    let expected = program_files.canonicalize()?.join(DESKTOP);
    let actual = current.canonicalize()?;
    // Compare the *resolved* image to the literal child of the protected root.
    // Resolving both children instead would also accept an installation redirected elsewhere.
    Ok(actual
        .as_os_str()
        .eq_ignore_ascii_case(expected.as_os_str())
        .then(|| program_files.join(DESKTOP)))
}

/// The resolved executable must be the installed image under the protected Program Files directory.
pub fn installed_gui() -> io::Result<Option<PathBuf>> {
    let Some(root) = program_files() else {
        return Ok(None);
    };
    installed_target(&std::env::current_exe()?, &root)
}

pub fn setup_version(path: &Path) -> Option<String> {
    let (filename, version) =
        crate::details::version_fields(path.to_str()?, "OriginalFilename", "ProductVersion");
    (filename == "TM-Setup.exe" && !version.is_empty()).then_some(version)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn admin_launch_is_opt_in_and_can_be_turned_off_again() {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let path = format!(r"Software\TM.Test.Launch.{}", std::process::id());
        assert!(!read_admin_preference(&hkcu, &path).unwrap());
        write_admin_preference(&hkcu, &path, true).unwrap();
        assert!(read_admin_preference(&hkcu, &path).unwrap());
        write_admin_preference(&hkcu, &path, false).unwrap();
        assert!(!read_admin_preference(&hkcu, &path).unwrap());
        hkcu.delete_subkey(&path).unwrap();
    }

    #[test]
    fn only_the_installed_image_is_selected_even_if_a_portable_copy_has_the_same_name() {
        let dir = std::env::temp_dir().join(format!("tm-install-policy-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let pf = dir.join("Program Files");
        let installed = pf.join(DESKTOP);
        let portable = dir.join(DESKTOP);
        for p in [&installed, &portable] {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b"fixture").unwrap();
        }
        let installed_match = installed_target(&installed, &pf).unwrap();
        let portable_match = installed_target(&portable, &pf).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(installed_match.as_ref(), Some(&installed));
        assert_eq!(portable_match, None);
    }
}
