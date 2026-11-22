use super::{check, from_pcwstr};
use std::{ffi::c_void, io, ptr};
use windows_sys::Win32::System::RemoteDesktop::*;

#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    pub id: u32,
    pub name: String,
    pub station: String,
    pub state: i32,
    pub logon_time: Option<i64>,
}

impl Session {
    #[allow(non_upper_case_globals)]
    pub fn state_name(&self) -> &'static str {
        match self.state {
            WTSActive => "Активен",
            WTSConnected => "Подключён",
            WTSDisconnected => "Отключён",
            WTSIdle => "Ожидание",
            WTSShadow => "Удалённое управление",
            WTSConnectQuery => "Подключение",
            WTSListen => "Ожидание подключения",
            WTSReset => "Сброс",
            WTSDown => "Не работает",
            WTSInit => "Инициализация",
            _ => "Неизвестно",
        }
    }
    #[allow(non_upper_case_globals)]
    pub fn can_disconnect(&self) -> bool {
        matches!(self.state, WTSActive | WTSConnected | WTSIdle | WTSShadow)
    }
}

struct WtsMemory(*mut c_void);
impl Drop for WtsMemory {
    fn drop(&mut self) {
        unsafe {
            WTSFreeMemory(self.0);
        }
    }
}

fn query(id: u32, class: WTS_INFO_CLASS) -> io::Result<(WtsMemory, usize)> {
    let mut ptr = ptr::null_mut();
    let mut len = 0;
    check(unsafe {
        WTSQuerySessionInformationW(WTS_CURRENT_SERVER_HANDLE, id, class, &mut ptr, &mut len)
    })?;
    if ptr.is_null() {
        return Err(io::Error::other("Не удалось получить сведения о сеансе"));
    }
    Ok((WtsMemory(ptr.cast()), len as usize))
}
fn text(id: u32, class: WTS_INFO_CLASS) -> Option<String> {
    let (memory, bytes) = query(id, class).ok()?;
    let units = unsafe { std::slice::from_raw_parts(memory.0.cast::<u16>(), bytes / 2) };
    let end = units
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(units.len());
    Some(String::from_utf16_lossy(&units[..end]))
}
fn logon(id: u32) -> Option<i64> {
    let (memory, bytes) = query(id, WTSSessionInfo).ok()?;
    if bytes < size_of::<WTSINFOW>() {
        return None;
    }
    let t = unsafe { (*(memory.0.cast::<WTSINFOW>())).LogonTime };
    (t > 0).then_some(t)
}
pub fn list() -> io::Result<Vec<Session>> {
    let mut ptr = ptr::null_mut();
    let mut count = 0;
    check(unsafe { WTSEnumerateSessionsW(WTS_CURRENT_SERVER_HANDLE, 0, 1, &mut ptr, &mut count) })?;
    if ptr.is_null() {
        return Ok(Vec::new());
    }
    let _owned = WtsMemory(ptr.cast());
    let mut rows = Vec::new();
    for entry in unsafe { std::slice::from_raw_parts(ptr, count as usize) } {
        if entry.SessionId == 0 || entry.State == WTSListen {
            continue;
        }
        let Some(name) = text(entry.SessionId, WTSUserName).filter(|v| !v.is_empty()) else {
            continue;
        };
        let domain = text(entry.SessionId, WTSDomainName).unwrap_or_default();
        rows.push(Session {
            id: entry.SessionId,
            name: if domain.is_empty() {
                name
            } else {
                format!(r"{domain}\{name}")
            },
            station: unsafe { from_pcwstr(entry.pWinStationName) },
            state: entry.State,
            logon_time: logon(entry.SessionId),
        });
    }
    rows.sort_by_cached_key(|s| s.name.to_lowercase());
    Ok(rows)
}

pub fn disconnect(session: &Session, sign_out: bool) -> io::Result<()> {
    if session.logon_time.is_none()
        || !list()?.iter().any(|now| {
            now.id == session.id && now.name == session.name && now.logon_time == session.logon_time
        })
    {
        return Err(io::Error::other(
            "Не удалось подтвердить пользователя и время входа в выбранный сеанс.",
        ));
    }
    check(unsafe {
        if sign_out {
            WTSLogoffSession(WTS_CURRENT_SERVER_HANDLE, session.id, 0)
        } else {
            WTSDisconnectSession(WTS_CURRENT_SERVER_HANDLE, session.id, 0)
        }
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn enumerates_interactive_sessions_without_changing_them() {
        let sessions = super::list().unwrap();
        assert!(sessions.iter().all(|s| s.id != 0 && !s.name.is_empty()));
    }
}
