use super::{Binding, checked, live, thread_binding};
use std::{
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    sync::OnceLock,
};
use tm_core::ProcessKey;
use windows_sys::Win32::{
    Foundation::{
        ERROR_INVALID_PARAMETER, ERROR_NO_MORE_FILES, FILETIME, HANDLE, INVALID_HANDLE_VALUE,
        LocalFree,
    },
    System::{
        Diagnostics::ToolHelp::*,
        LibraryLoader::{GetModuleHandleW, GetProcAddress},
        Threading::*,
    },
};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct ThreadKey {
    pub owner: ProcessKey,
    pub tid: u32,
    pub created_at: u64,
}
#[derive(Clone, Debug)]
pub struct ThreadRow {
    pub tid: u32,
    pub key: Option<ThreadKey>,
    pub name: String,
    pub cpu_ticks: Option<u64>,
    pub current: Option<Binding>,
    pub unavailable: Option<String>,
}
fn open(id: u32, rights: u32) -> io::Result<OwnedHandle> {
    let h = unsafe { OpenThread(rights, 0, id) };
    if h.is_null() {
        Err(io::Error::last_os_error())
    } else {
        Ok(unsafe { OwnedHandle::from_raw_handle(h) })
    }
}
fn times(h: &OwnedHandle) -> io::Result<(u64, u64)> {
    let (mut start, mut exit, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    checked(unsafe {
        GetThreadTimes(
            h.as_raw_handle(),
            &mut start,
            &mut exit,
            &mut kernel,
            &mut user,
        )
    })?;
    let start = crate::ticks(start);
    if start == 0 {
        return Err(io::Error::other(
            "Windows не вернула время создания потока.",
        ));
    }
    Ok((
        start,
        crate::ticks(kernel).saturating_add(crate::ticks(user)),
    ))
}
fn gone() -> io::Error {
    io::Error::new(
        io::ErrorKind::NotFound,
        "Выбранный экземпляр потока завершён или сменился.",
    )
}
pub(super) fn verified_thread(key: ThreadKey, write: bool) -> io::Result<OwnedHandle> {
    let rights = THREAD_QUERY_LIMITED_INFORMATION
        | THREAD_SYNCHRONIZE
        | if write { THREAD_SET_INFORMATION } else { 0 };
    let h = open(key.tid, rights).map_err(|e| {
        if e.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32) {
            gone()
        } else {
            e
        }
    })?;
    if unsafe { GetProcessIdOfThread(h.as_raw_handle()) } != key.owner.pid
        || times(&h)?.0 != key.created_at
    {
        return Err(gone());
    }
    live(&h, "Поток")?;
    Ok(h)
}
fn description(h: &OwnedHandle) -> String {
    type Get = unsafe extern "system" fn(HANDLE, *mut *mut u16) -> i32;
    static GET: OnceLock<Option<Get>> = OnceLock::new();
    let Some(get) = *GET.get_or_init(|| unsafe {
        let lib = GetModuleHandleW(windows_sys::core::w!("KernelBase.dll"));
        if lib.is_null() {
            return None;
        }
        GetProcAddress(lib, c"GetThreadDescription".as_ptr().cast())
            .map(|f| std::mem::transmute::<unsafe extern "system" fn() -> isize, Get>(f))
    }) else {
        return String::new();
    };
    let mut text = std::ptr::null_mut();
    if unsafe { get(h.as_raw_handle(), &mut text) } < 0 || text.is_null() {
        return String::new();
    }
    unsafe {
        let mut len = 0;
        while len < 256 && *text.add(len) != 0 {
            len += 1;
        }
        let result = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
        LocalFree(text.cast());
        result.split_whitespace().collect::<Vec<_>>().join(" ")
    }
}
fn row(owner: ProcessKey, tid: u32) -> io::Result<Option<ThreadRow>> {
    let h = open(tid, THREAD_QUERY_LIMITED_INFORMATION)?;
    if unsafe { GetProcessIdOfThread(h.as_raw_handle()) } != owner.pid {
        return Ok(None);
    }
    let (stamp, cpu) = times(&h)?;
    Ok(Some(ThreadRow {
        tid,
        key: Some(ThreadKey {
            owner,
            tid,
            created_at: stamp,
        }),
        name: description(&h),
        cpu_ticks: Some(cpu),
        current: thread_binding(&h).ok(),
        unavailable: None,
    }))
}
pub fn list_threads(owner: ProcessKey) -> io::Result<Vec<ThreadRow>> {
    let process = super::verified(owner, PROCESS_SYNCHRONIZE)?;
    live(&process, "Процесс")?;
    let raw = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
    if raw == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    let snapshot = unsafe { OwnedHandle::from_raw_handle(raw) };
    let mut entry = THREADENTRY32 {
        dwSize: size_of::<THREADENTRY32>() as u32,
        ..Default::default()
    };
    let mut ok = unsafe { Thread32First(snapshot.as_raw_handle(), &mut entry) };
    let mut rows = Vec::new();
    while ok != 0 {
        if entry.th32OwnerProcessID == owner.pid {
            let tid = entry.th32ThreadID;
            match row(owner, tid) {
                Ok(Some(r)) => rows.push(r),
                Ok(None) => (),
                Err(e) if e.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32) => (), // exited after snapshot
                Err(e) => rows.push(ThreadRow {
                    tid,
                    key: None,
                    name: String::new(),
                    cpu_ticks: None,
                    current: None,
                    unavailable: Some(e.to_string()),
                }),
            }
        }
        entry.dwSize = size_of::<THREADENTRY32>() as u32;
        ok = unsafe { Thread32Next(snapshot.as_raw_handle(), &mut entry) };
    }
    let e = io::Error::last_os_error();
    if e.raw_os_error() != Some(ERROR_NO_MORE_FILES as i32) {
        return Err(e);
    }
    live(&process, "Процесс")?;
    rows.sort_unstable_by_key(|r| (std::cmp::Reverse(r.cpu_ticks), r.tid));
    Ok(rows)
}
