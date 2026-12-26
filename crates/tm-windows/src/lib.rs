//! Windows process enumeration, point-in-time counters and process control.

pub mod details;
pub mod i18n;
pub mod installation;
pub mod management;
pub mod performance;
mod publication;
pub(crate) fn format_file_time(ticks: u64, local: bool) -> Option<String> {
    use windows_sys::Win32::{
        Foundation::{FILETIME, SYSTEMTIME},
        Storage::FileSystem::FileTimeToLocalFileTime,
        System::Time::FileTimeToSystemTime,
    };
    if ticks == 0 {
        return None;
    }
    let mut file = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    if local {
        let mut converted = FILETIME::default();
        if unsafe { FileTimeToLocalFileTime(&file, &mut converted) } == 0 {
            return None;
        }
        file = converted;
    }
    let mut s = SYSTEMTIME::default();
    if unsafe { FileTimeToSystemTime(&file, &mut s) } == 0 {
        return None;
    }
    let date = format!("{:02}.{:02}.{}", s.wDay, s.wMonth, s.wYear);
    Some(if local {
        format!("{date} {:02}:{:02}", s.wHour, s.wMinute)
    } else {
        date
    })
}
use std::io::{self, ErrorKind};
use std::mem::size_of;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use tm_core::{ProcessKey, ProcessReading};
use windows_sys::Win32::Foundation::FILETIME;
use windows_sys::Win32::System::Diagnostics::ToolHelp::PROCESSENTRY32W;
use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows_sys::Win32::System::Threading::{
    ALL_PROCESSOR_GROUPS, GetActiveProcessorCount, GetProcessTimes, IsProcessCritical, OpenProcess,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE, QueryFullProcessImageNameW,
    TerminateProcess,
};

pub fn logical_cpus() -> u32 {
    unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) }
}

fn open_process(pid: u32, access: u32) -> io::Result<OwnedHandle> {
    let raw = unsafe { OpenProcess(access, 0, pid) };
    if raw.is_null() {
        return Err(io::Error::last_os_error());
    }
    // OpenProcess transfers one handle on success. OwnedHandle closes it.
    Ok(unsafe { OwnedHandle::from_raw_handle(raw) })
}

fn ticks(time: FILETIME) -> u64 {
    (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)
}

struct Times {
    created_at: u64,
    cpu: u64,
}

fn process_times(handle: &OwnedHandle) -> io::Result<Times> {
    let mut created = FILETIME::default();
    let mut exited = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    let ok = unsafe {
        GetProcessTimes(
            handle.as_raw_handle(),
            &mut created,
            &mut exited,
            &mut kernel,
            &mut user,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(Times {
        created_at: ticks(created),
        cpu: ticks(kernel) + ticks(user),
    })
}

fn working_set(handle: &OwnedHandle) -> Option<u64> {
    let size = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    let mut counters = PROCESS_MEMORY_COUNTERS {
        cb: size,
        ..Default::default()
    };
    let ok = unsafe { K32GetProcessMemoryInfo(handle.as_raw_handle(), &mut counters, size) };
    (ok != 0).then_some(counters.WorkingSetSize as u64)
}

fn image_name(handle: &OwnedHandle, buffer: &mut [u16]) -> Option<String> {
    let mut len = buffer.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(handle.as_raw_handle(), 0, buffer.as_mut_ptr(), &mut len)
    };
    if ok == 0 {
        return None;
    }
    let path = &buffer[..len as usize];
    let name = path.rsplit(|&c| c == u16::from(b'\\')).next()?;
    (!name.is_empty()).then(|| String::from_utf16_lossy(name))
}

fn read_process(entry: &PROCESSENTRY32W, path_buffer: &mut [u16]) -> ProcessReading {
    let pid = entry.th32ProcessID;
    let handle = open_process(pid, PROCESS_QUERY_LIMITED_INFORMATION).ok();
    // A PID in the snapshot may have been recycled before OpenProcess. Derive
    // both the displayed executable and its actionable identity from one handle.
    let verified_name = handle.as_ref().and_then(|h| image_name(h, path_buffer));
    let times = handle.as_ref().and_then(|h| process_times(h).ok());
    let key = ProcessKey {
        pid,
        created_at: verified_name
            .as_ref()
            .and(times.as_ref())
            .map(|t| t.created_at),
    };
    let name = verified_name.unwrap_or_else(|| {
        let chars = &entry.szExeFile;
        let len = chars.iter().position(|&c| c == 0).unwrap_or(chars.len());
        String::from_utf16_lossy(&chars[..len])
    });
    ProcessReading {
        key,
        name,
        cpu_ticks: times.map(|t| t.cpu),
        memory_bytes: handle.as_ref().and_then(working_set),
    }
}

/// A missing counter is common for protected processes. Keep the row so its
/// name and PID remain visible even when the process cannot be queried.
pub fn processes() -> io::Result<Vec<ProcessReading>> {
    let mut buffer = vec![0_u16; 32768];
    Ok(details::entries()?
        .iter()
        .map(|entry| read_process(entry, &mut buffer))
        .collect())
}
/// Pin one process object through identity validation and termination.
pub fn end_process(key: ProcessKey) -> io::Result<()> {
    if matches!(key.pid, 0 | 4) || key.pid == std::process::id() {
        return Err(io::Error::new(
            ErrorKind::PermissionDenied,
            "Этот процесс нельзя завершить.",
        ));
    }
    let expected = key.created_at.ok_or_else(|| {
        io::Error::new(
            ErrorKind::PermissionDenied,
            "Не удалось проверить время создания процесса.",
        )
    })?;
    let handle = open_process(
        key.pid,
        PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE,
    )?;
    if process_times(&handle)?.created_at != expected {
        return Err(io::Error::new(
            ErrorKind::NotFound,
            "Выбранный экземпляр процесса уже завершён.",
        ));
    }
    let mut critical = 0;
    if unsafe { IsProcessCritical(handle.as_raw_handle(), &mut critical) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if critical != 0 {
        return Err(io::Error::new(
            ErrorKind::PermissionDenied,
            "Windows помечает этот процесс как критический.",
        ));
    }
    if unsafe { TerminateProcess(handle.as_raw_handle(), 1) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
mod tests;
