pub mod network_history;
pub mod services;
pub mod sessions;
pub mod startup;

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;

fn wide(value: impl AsRef<OsStr>) -> Vec<u16> {
    value.as_ref().encode_wide().chain(Some(0)).collect()
}

unsafe fn from_pcwstr(raw: *const u16) -> String {
    if raw.is_null() {
        return String::new();
    }
    let mut len = 0;
    while unsafe { *raw.add(len) } != 0 {
        len += 1;
    }
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(raw, len) })
}

fn check(success: i32) -> std::io::Result<()> {
    if success == 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    }
}
