use std::{
    collections::HashMap,
    ffi::c_void,
    mem::size_of,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr,
};
use windows_sys::Win32::{
    Foundation::*, Graphics::Dwm::*, Security::*, Storage::FileSystem::*,
    System::Threading::OpenProcessToken, UI::WindowsAndMessaging::*,
};

pub(super) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

pub(super) fn windows() -> HashMap<u32, HWND> {
    unsafe extern "system" fn visit(hwnd: HWND, extra: LPARAM) -> i32 {
        unsafe {
            if IsWindowVisible(hwnd) == 0
                || !GetWindow(hwnd, GW_OWNER).is_null()
                || GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW != 0
            {
                return 1;
            }
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid == 0 || !has_caption(hwnd, pid) {
                return 1;
            }
            let mut cloaked = 0u32;
            DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED as u32, (&raw mut cloaked).cast(), 4);
            if cloaked == 0 {
                (&mut *(extra as *mut HashMap<u32, HWND>))
                    .entry(pid)
                    .or_insert(hwnd);
            }
        }
        1
    }
    let mut result = HashMap::new();
    unsafe {
        EnumWindows(Some(visit), (&raw mut result) as isize);
    }
    result
}
fn has_caption(hwnd: HWND, pid: u32) -> bool {
    if pid != std::process::id() {
        // For another process, USER32 reads the window's cached caption.
        return unsafe { GetWindowTextLengthW(hwnd) > 0 };
    }
    // In-process GetWindowTextLengthW sends WM_GETTEXTLENGTH synchronously. At
    // exit the window thread joins this sampler and can no longer reply.
    let mut length = 0;
    let answered = unsafe {
        SendMessageTimeoutW(
            hwnd,
            WM_GETTEXTLENGTH,
            0,
            0,
            SMTO_ABORTIFHUNG | SMTO_BLOCK | SMTO_ERRORONEXIT,
            50,
            &mut length,
        )
    };
    answered != 0 && length != 0
}

pub(super) fn owner(h: &OwnedHandle) -> Option<String> {
    unsafe {
        let mut token = ptr::null_mut();
        if OpenProcessToken(h.as_raw_handle(), TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        let token = OwnedHandle::from_raw_handle(token);
        let mut needed = 0;
        GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            ptr::null_mut(),
            0,
            &mut needed,
        );
        if needed == 0 {
            return None;
        }
        let mut buf = vec![0usize; (needed as usize).div_ceil(size_of::<usize>())];
        if GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            buf.as_mut_ptr().cast(),
            needed,
            &mut needed,
        ) == 0
        {
            return None;
        }
        let sid = (*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid;
        let (mut name, mut domain) = (vec![0u16; 256], vec![0u16; 256]);
        let (mut n, mut d, mut kind) = (256, 256, 0);
        if LookupAccountSidW(
            ptr::null(),
            sid,
            name.as_mut_ptr(),
            &mut n,
            domain.as_mut_ptr(),
            &mut d,
            &mut kind,
        ) == 0
        {
            return None;
        }
        Some(String::from_utf16_lossy(&name[..n as usize]))
    }
}

pub(crate) fn version(path: &str) -> (String, String) {
    version_fields(path, "FileDescription", "CompanyName")
}

pub(crate) fn version_fields(path: &str, first: &str, second: &str) -> (String, String) {
    use std::path::{Component, Path, Prefix};
    let Some(Component::Prefix(prefix)) = Path::new(path).components().next() else {
        return Default::default();
    };
    let letter = match prefix.kind() {
        Prefix::Disk(c) | Prefix::VerbatimDisk(c) => c,
        _ => return Default::default(),
    };
    let drive = [u16::from(letter), u16::from(b':'), u16::from(b'\\'), 0];
    if unsafe { GetDriveTypeW(drive.as_ptr()) }
        == windows_sys::Win32::System::WindowsProgramming::DRIVE_REMOTE
    {
        return Default::default();
    }
    let path = wide(path);
    unsafe {
        let size = GetFileVersionInfoSizeW(path.as_ptr(), ptr::null_mut());
        if size == 0 || size > 16 * 1024 * 1024 {
            return Default::default();
        }
        let mut data = vec![0u32; (size as usize).div_ceil(4)];
        if GetFileVersionInfoW(path.as_ptr(), 0, size, data.as_mut_ptr().cast()) == 0 {
            return Default::default();
        }
        let lookup = |key: &str| {
            let mut ptr: *mut c_void = ptr::null_mut();
            let mut len = 0;
            let ok = VerQueryValueW(data.as_ptr().cast(), wide(key).as_ptr(), &mut ptr, &mut len);
            (ok != 0 && !ptr.is_null() && len > 0).then_some((ptr, len))
        };
        let words = |p: *mut c_void, wanted: usize| {
            let offset = (p as usize).checked_sub(data.as_ptr() as usize)?;
            if !offset.is_multiple_of(2) {
                return None;
            }
            let remaining = (size as usize).checked_sub(offset)? / 2;
            Some(std::slice::from_raw_parts(
                p.cast::<u16>(),
                wanted.min(remaining),
            ))
        };
        let Some((langs, len)) = lookup(r"\VarFileInfo\Translation") else {
            return Default::default();
        };
        if len < 4 {
            return Default::default();
        }
        let Some(table) = words(langs, 2).and_then(|v| v.first_chunk::<2>()) else {
            return Default::default();
        };
        let field = |name: &str| {
            lookup(&format!(
                r"\StringFileInfo\{:04x}{:04x}\{}",
                table[0], table[1], name
            ))
            .and_then(|(p, n)| words(p, n as usize))
            .map(|units| {
                // Some vendors return a block containing the next version field
                // after an embedded NUL. The requested string ends at the first NUL.
                super::super::performance::wide_text(units)
                    .trim()
                    .to_owned()
            })
            .unwrap_or_default()
        };
        (field(first), field(second))
    }
}

#[cfg(test)]
mod window_tests {
    use super::*;
    use std::{sync::mpsc, thread, time::Duration};
    use windows_sys::core::w;

    #[test]
    fn monitor_does_not_wait_for_its_own_closing_window_to_answer() {
        // Hidden top-level window, never shown. Its thread stops pumping messages
        // just as the real window does when joining the monitor during shutdown.
        unsafe {
            let hwnd = CreateWindowExW(
                0,
                w!("STATIC"),
                w!("TM caption"),
                WS_POPUP,
                0,
                0,
                1,
                1,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
            );
            assert!(!hwnd.is_null());
            let pid = std::process::id();
            assert!(has_caption(hwnd, pid));
            let (tx, rx) = mpsc::channel();
            let raw = hwnd as usize;
            let worker = thread::spawn(move || {
                let _ = tx.send(has_caption(raw as HWND, pid));
            });
            let result = rx.recv_timeout(Duration::from_secs(1));
            // Release any pending sent message even on failure so the test cannot hang.
            PeekMessageW(&mut MSG::default(), ptr::null_mut(), 0, 0, PM_NOREMOVE);
            SetWindowTextW(hwnd, w!(""));
            let empty = has_caption(hwnd, pid);
            DestroyWindow(hwnd);
            worker.join().unwrap();
            assert_eq!(
                result,
                Ok(false),
                "unanswered window cannot supply a caption"
            );
            assert!(!empty);
        }
    }
}
