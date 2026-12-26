use std::{
    io,
    os::windows::io::{FromRawHandle, OwnedHandle},
    ptr,
    time::{Duration, Instant},
};
use tm_windows::i18n::fmt_tr;
use windows_sys::{
    Win32::{Foundation::*, System::Threading::CreateMutexW, UI::WindowsAndMessaging::*},
    core::w,
};

pub fn elevated() -> bool {
    // Elevation starts a new process; the primary token does not change between UI frames.
    static ELEVATED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ELEVATED.get_or_init(|| unsafe { windows_sys::Win32::UI::Shell::IsUserAnAdmin() != 0 })
}

pub fn request_elevation() -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::{System::Com::*, UI::Shell::*};

    let exe = std::env::current_exe()?;
    let file: Vec<_> = exe.as_os_str().encode_wide().chain(Some(0)).collect();
    let directory: Vec<_> = exe
        .parent()
        .ok_or_else(|| io::Error::other("Не найден каталог TM."))?
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect();
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC,
        lpVerb: w!("runas"),
        lpFile: file.as_ptr(),
        lpDirectory: directory.as_ptr(),
        nShow: SW_SHOWNORMAL,
        ..Default::default()
    };
    // At startup the shell call precedes the GUI event loop; wait for the handoff.
    let hr = unsafe {
        CoInitializeEx(
            ptr::null(),
            (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
        )
    };
    if hr < 0 && hr != RPC_E_CHANGED_MODE {
        return Err(io::Error::other(fmt_tr(
            "Не удалось открыть оболочку Windows: {0}",
            &[format!("{hr:#x}")],
        )));
    }
    let result = if unsafe { ShellExecuteExW(&mut info) } == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    };
    if hr >= 0 {
        unsafe { CoUninitialize() };
    }
    result
}

/// True only if another process took over this GUI launch.
pub fn relaunch_on_start(
    admin: bool,
    preference: impl FnOnce() -> io::Result<bool>,
    launch: impl FnOnce() -> io::Result<()>,
) -> io::Result<bool> {
    if admin || !preference()? {
        return Ok(false);
    }
    match launch() {
        Ok(()) => Ok(true),
        Err(e) if e.raw_os_error() == Some(ERROR_CANCELLED as i32) => Ok(false),
        Err(e) => Err(e),
    }
}

/// Both the tray and a second launch activate the existing window. SW_RESTORE
/// would also unmaximize an already visible window.
pub(crate) fn activate(hwnd: HWND) {
    unsafe {
        if IsIconic(hwnd) != 0 {
            ShowWindowAsync(hwnd, SW_RESTORE);
        } else if IsWindowVisible(hwnd) == 0 {
            ShowWindowAsync(hwnd, SW_SHOW);
        }
        SetForegroundWindow(hwnd);
    }
}
fn property() -> *const u16 {
    if elevated() {
        w!("Dufa.TM.AdminWindow")
    } else {
        w!("Dufa.TM.PrimaryWindow")
    }
}
pub struct Instance {
    _guard: OwnedHandle,
}
impl Instance {
    /// Retain one instance per interactive Windows session. Serialize even simultaneous launches.
    pub fn claim() -> io::Result<Option<Self>> {
        unsafe {
            let raw = CreateMutexW(
                ptr::null(),
                0,
                if elevated() {
                    w!("Local\\Dufa.TM.Admin")
                } else {
                    w!("Local\\Dufa.TM.Primary")
                },
            );
            if raw.is_null() {
                return Err(io::Error::last_os_error());
            }
            let exists = GetLastError() == ERROR_ALREADY_EXISTS;
            let handle = OwnedHandle::from_raw_handle(raw);
            if exists {
                let until = Instant::now() + Duration::from_secs(6);
                while Instant::now() < until {
                    let mut hwnd: HWND = ptr::null_mut();
                    EnumWindows(Some(find), (&raw mut hwnd) as isize);
                    if !hwnd.is_null() {
                        activate(hwnd);
                        return Ok(None);
                    }
                    std::thread::sleep(Duration::from_millis(80));
                }
                return Err(io::Error::other(
                    "Первый экземпляр диспетчера задач ещё запускается или не отвечает.",
                ));
            }
            Ok(Some(Self { _guard: handle }))
        }
    }
    pub fn mark(hwnd: HWND) {
        unsafe {
            SetPropW(hwnd, property(), 1usize as HANDLE);
        }
    }
}
unsafe extern "system" fn find(hwnd: HWND, lp: LPARAM) -> i32 {
    if unsafe { !GetPropW(hwnd, property()).is_null() } {
        unsafe { *(lp as *mut HWND) = hwnd };
        0
    } else {
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_ordinary_opted_in_gui_hands_off_after_consent() {
        assert!(!relaunch_on_start(true, || unreachable!(), || unreachable!()).unwrap());
        assert!(!relaunch_on_start(false, || Ok(false), || unreachable!()).unwrap());
        assert!(relaunch_on_start(false, || Ok(true), || Ok(())).unwrap());
        assert!(
            !relaunch_on_start(
                false,
                || Ok(true),
                || Err(io::Error::from_raw_os_error(ERROR_CANCELLED as i32))
            )
            .unwrap()
        );
        let denied = relaunch_on_start(
            false,
            || Ok(true),
            || Err(io::ErrorKind::PermissionDenied.into()),
        );
        assert_eq!(denied.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
    }
}
