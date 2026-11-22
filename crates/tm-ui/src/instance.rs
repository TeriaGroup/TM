use std::{
    io,
    os::windows::io::{FromRawHandle, OwnedHandle},
    ptr,
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{Foundation::*, System::Threading::CreateMutexW, UI::WindowsAndMessaging::*},
    core::w,
};

pub fn elevated() -> bool {
    // Elevation starts a new process; the primary token does not change between UI frames.
    static ELEVATED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ELEVATED.get_or_init(|| unsafe { windows_sys::Win32::UI::Shell::IsUserAnAdmin() != 0 })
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
