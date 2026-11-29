use std::{io, ptr, slice};
use windows_sys::{
    Win32::{Foundation::ERROR_NOT_FOUND, Security::Credentials::*},
    core::w,
};

const TARGET: *const u16 = w!("TM:github.com/TeriaGroup/TM");

pub(super) fn read() -> io::Result<Option<String>> {
    let mut record = ptr::null_mut();
    unsafe {
        if CredReadW(TARGET, CRED_TYPE_GENERIC, 0, &mut record) == 0 {
            let e = io::Error::last_os_error();
            return if e.raw_os_error() == Some(ERROR_NOT_FOUND as i32) {
                Ok(None)
            } else {
                Err(e)
            };
        }
        let item = &*record;
        let token = if item.CredentialBlobSize == 0 {
            Ok(None)
        } else {
            std::str::from_utf8(slice::from_raw_parts(
                item.CredentialBlob,
                item.CredentialBlobSize as usize,
            ))
            .map(|s| Some(s.to_owned()))
            .map_err(io::Error::other)
        };
        CredFree(record.cast());
        token
    }
}
