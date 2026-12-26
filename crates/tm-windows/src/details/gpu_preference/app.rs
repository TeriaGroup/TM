use super::ProcessKey;
use std::{
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::Path,
    ptr,
};
use windows_sys::Win32::{
    Foundation::{
        APPMODEL_ERROR_NO_APPLICATION, APPMODEL_ERROR_NO_PACKAGE, ERROR_INSUFFICIENT_BUFFER,
        ERROR_SUCCESS, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT,
    },
    Security::{
        EqualSid, GetTokenInformation, SECURITY_MAX_SID_SIZE, TOKEN_QUERY, TOKEN_USER, TokenUser,
    },
    Storage::Packaging::Appx::{GetApplicationUserModelId, GetPackageFullName},
    System::Threading::{
        GetCurrentProcess, OpenProcessToken, PROCESS_SYNCHRONIZE, WaitForSingleObject,
    },
};

// TOKEN_USER contains a SID pointing into the returned, aligned allocation.
fn user(process: HANDLE) -> io::Result<Vec<usize>> {
    let mut token = ptr::null_mut();
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let token = unsafe { OwnedHandle::from_raw_handle(token) };
    let size = size_of::<TOKEN_USER>() + SECURITY_MAX_SID_SIZE as usize;
    let mut data = vec![0usize; size.div_ceil(size_of::<usize>())];
    let mut used = 0;
    if unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            data.as_mut_ptr().cast(),
            size as u32,
            &mut used,
        )
    } == 0
    {
        Err(io::Error::last_os_error())
    } else {
        Ok(data)
    }
}

pub(super) fn identity(key: ProcessKey) -> io::Result<(OwnedHandle, String)> {
    if key.pid <= 4 {
        return Err(io::Error::other(
            "У системной записи нет настраиваемого приложения.",
        ));
    }
    let handle = super::super::actions::verified(key, PROCESS_SYNCHRONIZE)?;
    match unsafe { WaitForSingleObject(handle.as_raw_handle(), 0) } {
        WAIT_TIMEOUT => (),
        WAIT_OBJECT_0 => {
            return Err(io::Error::other(crate::i18n::tr(
                "Выбранный экземпляр процесса уже завершён.",
            )));
        }
        _ => return Err(io::Error::last_os_error()),
    }
    let a = user(handle.as_raw_handle())?;
    let b = user(unsafe { GetCurrentProcess() })?;
    if unsafe {
        EqualSid(
            (*a.as_ptr().cast::<TOKEN_USER>()).User.Sid,
            (*b.as_ptr().cast::<TOKEN_USER>()).User.Sid,
        )
    } == 0
    {
        return Err(io::Error::other(
            "Настройка GPU доступна только для приложений текущего пользователя.",
        ));
    }
    let mut len = 0;
    let application = match unsafe {
        GetPackageFullName(handle.as_raw_handle(), &mut len, ptr::null_mut())
    } {
        APPMODEL_ERROR_NO_PACKAGE => {
            let wide = super::super::path_wide(&handle).ok_or_else(io::Error::last_os_error)?;
            // Never persist a lossy path as the Windows setting for a different executable.
            let path = String::from_utf16(&wide)
                .map_err(|_| io::Error::other("Не удалось прочитать точный путь приложения."))?;
            if !Path::new(&path).is_absolute() {
                return Err(io::Error::other(
                    "Не удалось определить полный путь приложения.",
                ));
            }
            path
        }
        ERROR_INSUFFICIENT_BUFFER => {
            let mut id = [0u16; 256];
            let mut n = id.len() as u32;
            let error = unsafe {
                GetApplicationUserModelId(handle.as_raw_handle(), &mut n, id.as_mut_ptr())
            };
            if error == APPMODEL_ERROR_NO_APPLICATION {
                return Err(io::Error::other(crate::i18n::tr(
                    "У этого процесса пакета нет отдельного идентификатора приложения. Выберите основной процесс программы.",
                )));
            }
            if error != ERROR_SUCCESS {
                return Err(io::Error::other(crate::i18n::fmt_tr(
                    "Windows не предоставила идентификатор приложения пакета (код {0}).",
                    &[error.to_string()],
                )));
            }
            let text = id
                .get(..n as usize)
                .and_then(|s| s.strip_suffix(&[0]))
                .and_then(|s| String::from_utf16(s).ok())
                .filter(|s| {
                    !s.contains('\0')
                        && s.split_once('!')
                            .is_some_and(|(p, a)| !p.is_empty() && !a.is_empty())
                });
            text.ok_or_else(|| {
                io::Error::other("Не удалось подтвердить идентификатор приложения пакета.")
            })?
        }
        code => return Err(io::Error::from_raw_os_error(code as i32)),
    };
    Ok((handle, application))
}
