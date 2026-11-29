//! Plan changes for the standard, rollback-aware MSI registry and shortcut actions.
mod system_route;
use std::{
    ffi::OsString,
    fs, io,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    ptr,
};
use windows::{
    Win32::{
        Foundation::RPC_E_CHANGED_MODE,
        Storage::EnhancedStorage::PKEY_AppUserModel_ID,
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize, IPersistFile, STGM_READ, StructuredStorage::PropVariantToString,
        },
        UI::Shell::{IShellLinkW, PropertiesSystem::IPropertyStore, ShellLink},
    },
    core::{HSTRING, Interface},
};
use windows_sys::{
    Win32::System::ApplicationInstallationAndServicing::{
        MSIHANDLE, MsiGetTargetPathW, MsiSetPropertyW,
    },
    core::w,
};

fn text(buf: &[u16]) -> OsString {
    OsString::from_wide(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(buf.len())])
}

fn directory(session: MSIHANDLE, id: *const u16) -> Result<PathBuf, u32> {
    let mut buf = vec![0; 32768];
    let mut count = buf.len() as u32;
    let rc = unsafe { MsiGetTargetPathW(session, id, buf.as_mut_ptr(), &mut count) };
    if rc != 0 {
        return Err(rc);
    }
    Ok(PathBuf::from(text(&buf)))
}

const APP_ID: &str = "DUFA14.TM.PersonalTaskManager";

fn matches_link(path: &Path, expected: &Path) -> windows::core::Result<bool> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.cast::<IPersistFile>()?
            .Load(&HSTRING::from(path), STGM_READ)?;
        // Read only. Resolve() could search for, update, or display a missing target.
        let mut buf = vec![0; 32768];
        link.GetPath(&mut buf, ptr::null_mut(), 0)?;
        if !text(&buf).eq_ignore_ascii_case(expected.as_os_str()) {
            return Ok(false);
        }
        link.GetArguments(&mut buf)?;
        if buf[0] != 0 {
            return Ok(false);
        }
        let id = link
            .cast::<IPropertyStore>()?
            .GetValue(&PKEY_AppUserModel_ID)?;
        PropVariantToString(&id, &mut buf)?;
        Ok(text(&buf) == APP_ID)
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Slot {
    Free,
    Ours,
    Foreign,
}

fn inspect(path: &Path, expected: &Path) -> Slot {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Slot::Free,
        Ok(meta) if meta.file_type().is_file() => {}
        _ => return Slot::Foreign,
    }
    let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    if hr.is_err() && hr != RPC_E_CHANGED_MODE {
        return Slot::Foreign;
    }
    let ours = matches_link(path, expected).unwrap_or(false);
    if hr.is_ok() {
        unsafe { CoUninitialize() };
    }
    if ours { Slot::Ours } else { Slot::Foreign }
}

#[unsafe(no_mangle)]
pub extern "system" fn InspectMenuSlot(session: MSIHANDLE) -> u32 {
    let result = (|| {
        let link = directory(session, w!("PersonalTools"))?.join("Task Manager.lnk");
        let target = directory(session, w!("TmMenuApp"))?.join("TM.StartMenu.exe");
        Ok::<_, u32>(inspect(&link, &target))
    })();
    let state = match result {
        Ok(Slot::Free) => w!("free"),
        Ok(Slot::Ours) => w!("ours"),
        Ok(Slot::Foreign) => w!("foreign"),
        Err(rc) => return rc,
    };
    unsafe { MsiSetPropertyW(session, w!("TmSlot"), state) }
}

#[cfg(test)]
mod tests;
