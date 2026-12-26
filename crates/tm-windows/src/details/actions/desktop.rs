//! Open a normal task from the interactive Explorer desktop, not from TM's administrative token.
use std::{
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr,
};
use windows::{
    Win32::{
        System::{
            Com::{CLSCTX_LOCAL_SERVER, CoCreateInstance, IDispatch, IServiceProvider},
            Variant::VARIANT,
        },
        UI::Shell::{
            CSIDL_DESKTOP, IShellBrowser, IShellDispatch2, IShellFolderViewDual, IShellWindows,
            SID_STopLevelBrowser, SVGIO_BACKGROUND, SWC_DESKTOP, SWFO_NEEDDISPATCH, ShellWindows,
        },
    },
    core::{BSTR, Interface},
};
use windows_sys::Win32::{
    Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation},
    System::Threading::{OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION},
    UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId, SW_SHOWNORMAL},
};

fn regular_desktop() -> io::Result<()> {
    let window = unsafe { GetShellWindow() };
    let mut pid = 0;
    if window.is_null() || unsafe { GetWindowThreadProcessId(window, &mut pid) } == 0 || pid == 0 {
        return Err(io::Error::other("Рабочий стол Проводника недоступен."));
    }
    let process = crate::open_process(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
    let mut raw = ptr::null_mut();
    if unsafe { OpenProcessToken(process.as_raw_handle(), TOKEN_QUERY, &mut raw) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let token = unsafe { OwnedHandle::from_raw_handle(raw) };
    let mut info = TOKEN_ELEVATION::default();
    let mut len = 0;
    if unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenElevation,
            (&raw mut info).cast(),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    if info.TokenIsElevated != 0 {
        return Err(io::Error::other(
            "Проводник работает с правами администратора. Обычный запуск недоступен.",
        ));
    }
    Ok(())
}

// The TM command worker already owns an STA. Ask the *running desktop* for its automation object.
// A newly created Shell.Application would not establish the same privilege boundary.
fn automation() -> windows::core::Result<IShellDispatch2> {
    unsafe {
        let shell: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER)?;
        let mut hwnd = 0;
        let desktop = shell.FindWindowSW(
            &VARIANT::from(CSIDL_DESKTOP as i32),
            &VARIANT::default(),
            SWC_DESKTOP,
            &mut hwnd,
            SWFO_NEEDDISPATCH,
        )?;
        let browser: IShellBrowser = desktop
            .cast::<IServiceProvider>()?
            .QueryService(&SID_STopLevelBrowser)?;
        let view = browser.QueryActiveShellView()?;
        let background: IDispatch = view.GetItemObject(SVGIO_BACKGROUND)?;
        background
            .cast::<IShellFolderViewDual>()?
            .Application()?
            .cast()
    }
}
pub(super) fn open(file: &str, args: &str) -> io::Result<()> {
    regular_desktop()?;
    let result = automation().and_then(|shell| unsafe {
        shell.ShellExecute(
            &BSTR::from(file),
            &VARIANT::from(args),
            &VARIANT::default(),
            &VARIANT::from("open"),
            &VARIANT::from(SW_SHOWNORMAL),
        )
    });
    result.map_err(|e| {
        io::Error::other(crate::i18n::fmt_tr(
            "Проводник не выполнил обычный запуск: {0}",
            &[e.to_string()],
        ))
    })
}

#[cfg(test)]
mod tests;
