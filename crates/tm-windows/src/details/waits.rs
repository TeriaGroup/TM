use super::actions::verified;
use std::{
    ffi::c_void,
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::null_mut,
    sync::Once,
};
use tm_core::ProcessKey;
use windows_sys::Win32::{
    Foundation::{
        ERROR_MORE_DATA, ERROR_NO_MORE_FILES, ERROR_TOO_MANY_THREADS, FreeLibrary, GetLastError,
        INVALID_HANDLE_VALUE,
    },
    System::{
        Diagnostics::{Debug::*, ToolHelp::*},
        LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
        Threading::{GetProcessIdOfThread, OpenThread, THREAD_QUERY_LIMITED_INFORMATION},
    },
};

struct Session(*mut c_void);
impl Drop for Session {
    fn drop(&mut self) {
        unsafe { CloseThreadWaitChainSession(self.0) }
    }
}

fn session() -> io::Result<Session> {
    static COM_CALLBACKS: Once = Once::new();
    COM_CALLBACKS.call_once(|| unsafe {
        let ole = LoadLibraryExW(
            windows_sys::core::w!("ole32.dll"),
            null_mut(),
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        );
        if ole.is_null() {
            return;
        }
        match (
            GetProcAddress(ole, c"CoGetCallState".as_ptr().cast()),
            GetProcAddress(ole, c"CoGetActivationState".as_ptr().cast()),
        ) {
            (Some(call), Some(activation)) => {
                // The process-wide callback registration retains these function addresses.
                // Keep the system DLL loaded for the lifetime of the registration.
                RegisterWaitChainCOMCallback(
                    std::mem::transmute::<unsafe extern "system" fn() -> isize, PCOGETCALLSTATE>(
                        call,
                    ),
                    std::mem::transmute::<
                        unsafe extern "system" fn() -> isize,
                        PCOGETACTIVATIONSTATE,
                    >(activation),
                );
            }
            _ => {
                FreeLibrary(ole);
            }
        }
    });
    let handle = unsafe { OpenThreadWaitChainSession(0, None) };
    if handle.is_null() {
        Err(io::Error::last_os_error())
    } else {
        Ok(Session(handle))
    }
}

pub fn wait_chain(key: ProcessKey) -> io::Result<Vec<String>> {
    // Holding both objects prevents PID/TID reuse throughout a traversal.
    let _process = verified(key, 0)?;
    let session = session()?;
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let snapshot = OwnedHandle::from_raw_handle(snapshot);
        let mut entry = THREADENTRY32 {
            dwSize: size_of::<THREADENTRY32>() as u32,
            ..Default::default()
        };
        let mut ok = Thread32First(snapshot.as_raw_handle(), &mut entry);
        let mut report = vec![];
        while ok != 0 {
            if entry.th32OwnerProcessID == key.pid {
                let id = entry.th32ThreadID;
                let handle = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, 0, id);
                if !handle.is_null() {
                    let thread = OwnedHandle::from_raw_handle(handle);
                    if GetProcessIdOfThread(thread.as_raw_handle()) == key.pid
                        && let Some(line) = chain(&session, key.pid, id)
                    {
                        report.push(line);
                    }
                } else {
                    let error = io::Error::last_os_error();
                    if error.kind() == io::ErrorKind::PermissionDenied {
                        report.push(crate::i18n::fmt_tr(
                            "Поток {0} · доступ запрещён",
                            &[id.to_string()],
                        ));
                    }
                }
            }
            entry.dwSize = size_of::<THREADENTRY32>() as u32;
            ok = Thread32Next(snapshot.as_raw_handle(), &mut entry);
        }
        let error = GetLastError();
        if error != ERROR_NO_MORE_FILES {
            return Err(io::Error::from_raw_os_error(error as i32));
        }
        if report.is_empty() {
            report.push("Потоки недоступны или процесс завершился.".into());
        }
        Ok(report)
    }
}

fn chain(session: &Session, pid: u32, tid: u32) -> Option<String> {
    let mut nodes = [WAITCHAIN_NODE_INFO::default(); WCT_MAX_NODE_COUNT as usize];
    let mut count = WCT_MAX_NODE_COUNT;
    let mut cycle = 0;
    let flags = WCT_OUT_OF_PROC_FLAG | WCT_OUT_OF_PROC_COM_FLAG | WCT_OUT_OF_PROC_CS_FLAG;
    let ok = unsafe {
        GetThreadWaitChain(
            session.0,
            0,
            flags,
            tid,
            &mut count,
            nodes.as_mut_ptr(),
            &mut cycle,
        )
    };
    let truncated = if ok == 0 {
        let err = io::Error::last_os_error();
        match err.raw_os_error().map(|code| code as u32) {
            Some(ERROR_MORE_DATA | ERROR_TOO_MANY_THREADS) => true,
            _ => {
                return Some(crate::i18n::fmt_tr(
                    "Поток {0} · {1}",
                    &[tid.to_string(), err.to_string()],
                ));
            }
        }
    } else {
        false
    };
    let nodes = &nodes[..count.min(WCT_MAX_NODE_COUNT) as usize];
    let first = nodes.first()?;
    if first.ObjectType != WctThreadType {
        return None;
    }
    let owner = unsafe { first.Anonymous.ThreadObject };
    if owner.ProcessId != pid || owner.ThreadId != tid {
        return None;
    }
    let mut result = nodes.iter().map(describe).collect::<Vec<_>>().join(" → ");
    if cycle != 0 {
        result.push_str(" · взаимная блокировка");
    }
    if truncated {
        result.push_str(" · цепочка длиннее предела Windows");
    }
    Some(result)
}

#[allow(non_upper_case_globals)]
fn describe(node: &WAITCHAIN_NODE_INFO) -> String {
    let status = match node.ObjectStatus {
        WctStatusBlocked => "ожидание",
        WctStatusRunning => "выполняется",
        WctStatusNoAccess => "доступ запрещён",
        WctStatusOwned => "занят",
        WctStatusNotOwned => "свободен",
        WctStatusAbandoned => "оставлен владельцем",
        WctStatusPidOnly | WctStatusPidOnlyRpcss => "известен только процесс",
        WctStatusError => "ошибка",
        _ => "состояние неизвестно",
    };
    if node.ObjectType == WctThreadType {
        let t = unsafe { node.Anonymous.ThreadObject };
        return crate::i18n::fmt_tr(
            "PID {0} · поток {1} ({2})",
            &[
                t.ProcessId.to_string(),
                t.ThreadId.to_string(),
                status.to_string(),
            ],
        );
    }
    let kind = match node.ObjectType {
        WctCriticalSectionType => "Критическая секция",
        WctSendMessageType => "Отправка сообщения",
        WctMutexType => "Мьютекс",
        WctAlpcType => "ALPC",
        WctComType => "COM",
        WctThreadWaitType => "Ожидание потока",
        WctProcessWaitType => "Ожидание процесса",
        WctComActivationType => "Активация COM",
        WctSmbIoType => "SMB",
        WctSocketIoType => "Сокет",
        _ => "Объект ожидания",
    };
    let name = unsafe { &node.Anonymous.LockObject.ObjectName };
    let name =
        String::from_utf16_lossy(&name[..name.iter().position(|v| *v == 0).unwrap_or(name.len())]);
    if name.is_empty() {
        format!("{kind} ({status})")
    } else {
        format!("{kind} «{name}» ({status})")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn enumerates_the_current_process_threads() {
        let current = crate::processes()
            .unwrap()
            .into_iter()
            .find(|p| p.key.pid == std::process::id())
            .unwrap()
            .key;
        let rows = wait_chain(current).unwrap();
        assert!(
            rows.iter()
                .any(|row| row.contains(&format!("PID {}", current.pid))),
            "{rows:?}"
        );
        assert!(
            wait_chain(ProcessKey {
                created_at: None,
                ..current
            })
            .is_err()
        );
    }
}
