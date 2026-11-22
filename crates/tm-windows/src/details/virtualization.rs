use super::actions::{mutable, verified};
use std::{
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr,
};
use tm_core::ProcessKey;
use windows_sys::Win32::{
    Security::{
        GetTokenInformation, SetTokenInformation, TOKEN_ACCESS_MASK, TOKEN_ADJUST_DEFAULT,
        TOKEN_INFORMATION_CLASS, TOKEN_QUERY, TokenVirtualizationAllowed,
        TokenVirtualizationEnabled,
    },
    System::Threading::OpenProcessToken,
};

pub(super) fn open_token(
    process: &OwnedHandle,
    access: TOKEN_ACCESS_MASK,
) -> io::Result<OwnedHandle> {
    let mut token = ptr::null_mut();
    if unsafe { OpenProcessToken(process.as_raw_handle(), access, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { OwnedHandle::from_raw_handle(token) })
}

fn flag(token: &OwnedHandle, class: TOKEN_INFORMATION_CLASS) -> io::Result<bool> {
    let mut value = 0u32;
    let mut bytes = 0;
    if unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            class,
            (&raw mut value).cast(),
            size_of::<u32>() as u32,
            &mut bytes,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(value != 0)
}

pub(super) fn state(token: &OwnedHandle) -> io::Result<Option<bool>> {
    if !flag(token, TokenVirtualizationAllowed)? {
        return Ok(None);
    }
    flag(token, TokenVirtualizationEnabled).map(Some)
}
pub fn virtualization(key: ProcessKey) -> io::Result<Option<bool>> {
    let process = verified(key, 0)?;
    state(&open_token(&process, TOKEN_QUERY)?)
}
pub fn set_virtualization(key: ProcessKey, enabled: bool) -> io::Result<()> {
    let process = mutable(key, 0)?;
    let token = open_token(&process, TOKEN_QUERY | TOKEN_ADJUST_DEFAULT)?;
    let previous = state(&token)?.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::Unsupported,
            "Windows не разрешает виртуализацию UAC для этого процесса.",
        )
    })?;
    if previous == enabled {
        return Ok(());
    }
    let value = u32::from(enabled);
    if unsafe {
        SetTokenInformation(
            token.as_raw_handle(),
            TokenVirtualizationEnabled,
            (&raw const value).cast(),
            size_of_val(&value) as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_same_virtualization_state_from_the_sample_and_live_process() {
        use windows_sys::Win32::System::Threading::PROCESS_QUERY_LIMITED_INFORMATION;
        let pid = std::process::id();
        let handle = crate::open_process(pid, PROCESS_QUERY_LIMITED_INFORMATION).unwrap();
        let key = ProcessKey {
            pid,
            created_at: Some(crate::process_times(&handle).unwrap().created_at),
        };
        let extra = super::super::extra::collect(&handle);
        assert_eq!(virtualization(key).unwrap(), extra.virtualization);
        assert_ne!(extra.cell(21), "—");
        let stale = ProcessKey {
            pid,
            created_at: Some(0),
        };
        assert!(virtualization(stale).is_err());
    }
}
