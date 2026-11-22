//! Entry policy for the installed GUI. The shell alias and hotkey are owned by MSI.
use std::{
    ffi::{OsStr, OsString},
    io,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    ptr,
};
use windows_sys::Win32::{
    Foundation::ERROR_CANCELLED,
    System::Com::{
        COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
    },
    UI::{
        Shell::{SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW},
        WindowsAndMessaging::SW_SHOWNORMAL,
    },
};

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

#[derive(Debug, PartialEq, Eq)]
pub enum GuiStart {
    Here,
    Relaunched,
    Cancelled,
}

fn route(
    admin: bool,
    target: impl FnOnce() -> io::Result<Option<PathBuf>>,
    ask: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<GuiStart> {
    if admin {
        return Ok(GuiStart::Here);
    }
    let Some(target) = target()? else {
        return Ok(GuiStart::Here);
    };
    match ask(&target) {
        Ok(()) => Ok(GuiStart::Relaunched),
        Err(e) if e.raw_os_error() == Some(ERROR_CANCELLED as i32) => Ok(GuiStart::Cancelled),
        Err(e) => Err(e),
    }
}

/// Called after read-only command-line modes and before claiming a window or loading user settings.
pub fn start_gui(already_admin: bool) -> io::Result<GuiStart> {
    route(
        already_admin,
        || {
            let Some(root) = program_files() else {
                return Ok(None);
            };
            installed_target(&std::env::current_exe()?, &root)
        },
        request_admin,
    )
}

fn request_admin(target: &Path) -> io::Result<()> {
    fn wide(s: &OsStr) -> Vec<u16> {
        s.encode_wide().chain(Some(0)).collect()
    }
    let file = wide(target.as_os_str());
    let dir = wide(
        target
            .parent()
            .ok_or_else(|| io::Error::other("Нет каталога установленного TM."))?
            .as_os_str(),
    );
    // STA is recommended for shell verbs. This entry runs before the GUI initialises COM.
    let hr = unsafe {
        CoInitializeEx(
            ptr::null(),
            (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
        )
    };
    if hr < 0 {
        return Err(io::Error::other(format!(
            "Не удалось инициализировать оболочку Windows: {hr:#x}."
        )));
    }
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpVerb: windows_sys::core::w!("runas"),
        lpFile: file.as_ptr(),
        lpDirectory: dir.as_ptr(),
        nShow: SW_SHOWNORMAL,
        ..Default::default()
    };
    // No arguments from the initial process; only Windows can grant the new token.
    let result = if unsafe { ShellExecuteExW(&mut info) } != 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    };
    unsafe { CoUninitialize() };
    result
}

#[cfg(test)]
mod tests {
    use super::*;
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
    #[test]
    fn relaunch_is_once_and_cancellation_or_denial_never_falls_back_to_another_gui() {
        assert_eq!(
            route(true, || panic!(), |_| panic!()).unwrap(),
            GuiStart::Here
        );
        assert_eq!(
            route(false, || Ok(None), |_| panic!()).unwrap(),
            GuiStart::Here
        );
        let target = || Ok(Some(PathBuf::from(r"C:\Program Files").join(DESKTOP)));
        assert_eq!(
            route(false, target, |p| {
                assert!(p.ends_with(DESKTOP));
                Ok(())
            })
            .unwrap(),
            GuiStart::Relaunched
        );
        assert_eq!(
            route(false, target, |_| Err(io::Error::from_raw_os_error(1223))).unwrap(),
            GuiStart::Cancelled
        );
        assert_eq!(
            route(false, target, |_| Err(io::Error::from_raw_os_error(5)))
                .unwrap_err()
                .raw_os_error(),
            Some(5)
        );
    }
}
