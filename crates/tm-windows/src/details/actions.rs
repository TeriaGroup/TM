use super::{entries, metadata, path};
use crate::{open_process, process_times};
use std::{
    collections::{HashMap, HashSet},
    io,
    mem::size_of,
    os::windows::io::{AsRawHandle, OwnedHandle},
    ptr,
};
use tm_core::ProcessKey;
use windows_sys::Win32::{
    System::Threading::*,
    UI::{Shell::*, WindowsAndMessaging::*},
};
mod desktop;

fn checked(ok: i32) -> io::Result<()> {
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

pub(super) fn verified(k: ProcessKey, rights: u32) -> io::Result<OwnedHandle> {
    let stamp = k.created_at.ok_or_else(|| {
        io::Error::other(crate::i18n::tr(
            "Windows не предоставила идентификатор экземпляра процесса.",
        ))
    })?;
    let h = open_process(k.pid, PROCESS_QUERY_LIMITED_INFORMATION | rights)?;
    if process_times(&h)?.created_at != stamp {
        return Err(io::Error::other(crate::i18n::tr(
            "Этот экземпляр процесса уже завершён.",
        )));
    }
    Ok(h)
}
pub(super) fn mutable(k: ProcessKey, rights: u32) -> io::Result<OwnedHandle> {
    if k.pid <= 4 || k.pid == std::process::id() {
        return Err(io::Error::other(
            "Операция недоступна для выбранного процесса.",
        ));
    }
    let h = verified(k, rights)?;
    let mut critical = 0;
    checked(unsafe { IsProcessCritical(h.as_raw_handle(), &mut critical) })?;
    if critical != 0 {
        return Err(io::Error::other(
            "Windows помечает процесс как критический.",
        ));
    }
    Ok(h)
}

pub fn priority(k: ProcessKey, class: u32) -> io::Result<()> {
    if ![
        IDLE_PRIORITY_CLASS,
        BELOW_NORMAL_PRIORITY_CLASS,
        NORMAL_PRIORITY_CLASS,
        ABOVE_NORMAL_PRIORITY_CLASS,
        HIGH_PRIORITY_CLASS,
        REALTIME_PRIORITY_CLASS,
    ]
    .contains(&class)
    {
        return Err(io::Error::other("Неизвестный класс приоритета."));
    }
    let h = mutable(k, PROCESS_SET_INFORMATION)?;
    checked(unsafe { SetPriorityClass(h.as_raw_handle(), class) })
}

fn power_policy(h: &OwnedHandle) -> io::Result<PROCESS_POWER_THROTTLING_STATE> {
    let mut state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ..Default::default()
    };
    checked(unsafe {
        GetProcessInformation(
            h.as_raw_handle(),
            ProcessPowerThrottling,
            (&raw mut state).cast(),
            size_of_val(&state) as u32,
        )
    })?;
    Ok(state)
}

pub(super) fn efficiency(h: &OwnedHandle) -> Option<bool> {
    // Unavailable is distinct from a successful query of an automatic or disabled policy.
    let state = power_policy(h).ok()?;
    Some(state.ControlMask & state.StateMask & PROCESS_POWER_THROTTLING_EXECUTION_SPEED != 0)
}
pub fn set_efficiency(k: ProcessKey, on: bool) -> io::Result<()> {
    let h = mutable(k, PROCESS_SET_INFORMATION)?;
    let mut state = power_policy(&h)?;
    let speed = PROCESS_POWER_THROTTLING_EXECUTION_SPEED;
    // SetProcessInformation replaces the entire policy, including timer-resolution overrides.
    state.ControlMask |= speed;
    if on {
        state.StateMask |= speed;
    } else {
        state.StateMask &= !speed;
    }
    let original = unsafe { GetPriorityClass(h.as_raw_handle()) };
    if original == 0 {
        return Err(io::Error::last_os_error());
    }
    let priority = if on {
        IDLE_PRIORITY_CLASS
    } else if original == IDLE_PRIORITY_CLASS {
        NORMAL_PRIORITY_CLASS
    } else {
        original
    };
    if original != priority {
        checked(unsafe { SetPriorityClass(h.as_raw_handle(), priority) })?;
    }
    if let Err(err) = checked(unsafe {
        SetProcessInformation(
            h.as_raw_handle(),
            ProcessPowerThrottling,
            (&raw const state).cast(),
            size_of_val(&state) as u32,
        )
    }) {
        if original != priority {
            unsafe {
                SetPriorityClass(h.as_raw_handle(), original);
            }
        }
        return Err(err);
    }
    Ok(())
}
pub fn affinity(k: ProcessKey) -> io::Result<(usize, usize)> {
    let model = super::affinity::inspect(super::affinity::Target::Process(k))?;
    Ok((model.current.mask, model.groups[0].available))
}
pub fn set_affinity(k: ProcessKey, mask: usize) -> io::Result<()> {
    use super::affinity::{Binding, Target, apply, inspect};
    let model = inspect(Target::Process(k))?;
    apply(
        &model,
        Binding {
            mask,
            ..model.current
        },
    )
    .map(drop)
}
pub fn switch_to(k: ProcessKey) -> io::Result<()> {
    let _guard = verified(k, 0)?;
    let hwnd = metadata::windows()
        .get(&k.pid)
        .copied()
        .ok_or_else(|| io::Error::other("Нет доступного окна процесса."))?;
    unsafe {
        if IsIconic(hwnd) != 0 {
            ShowWindowAsync(hwnd, SW_RESTORE);
        }
        if SetForegroundWindow(hwnd) == 0 {
            return Err(io::Error::other(
                "Windows не разрешила переключить активное окно.",
            ));
        }
    }
    Ok(())
}
pub fn executable(k: ProcessKey) -> io::Result<String> {
    let h = verified(k, 0)?;
    path(&h).ok_or_else(io::Error::last_os_error)
}
pub fn location(k: ProcessKey) -> io::Result<()> {
    let path = executable(k)?;
    show_file(&path)
}
pub fn show_file(path: &str) -> io::Result<()> {
    if !std::path::Path::new(path).is_absolute() || !std::path::Path::new(path).is_file() {
        return Err(io::Error::other("Файл недоступен или перемещён."));
    }
    // The callers are the STA shell worker. Use a shell item rather than an
    // Explorer command line: commas, spaces and non-ASCII paths stay intact.
    let wide = metadata::wide(path);
    let mut item = ptr::null_mut();
    let parsed = unsafe {
        SHParseDisplayName(
            wide.as_ptr(),
            ptr::null_mut(),
            &mut item,
            0,
            ptr::null_mut(),
        )
    };
    if parsed < 0 || item.is_null() {
        return Err(io::Error::other(crate::i18n::fmt_tr(
            "Проводник не смог найти файл ({0}).",
            &[format!("{parsed:#x}")],
        )));
    }
    let result = unsafe { SHOpenFolderAndSelectItems(item, 0, ptr::null(), 0) };
    unsafe {
        windows_sys::Win32::System::Com::CoTaskMemFree(item.cast());
    }
    if result < 0 {
        Err(io::Error::other(crate::i18n::fmt_tr(
            "Не удалось показать файл в проводнике ({0}).",
            &[format!("{result:#x}")],
        )))
    } else {
        Ok(())
    }
}
pub fn shell(verb: &str, file: &str, args: &str) -> io::Result<()> {
    // "Open" in an administrative TM still means the interactive user's ordinary shell.
    // Never silently retry in this process if that shell is unavailable.
    if verb == "open" && unsafe { IsUserAnAdmin() } != 0 {
        return desktop::open(file, args);
    }
    let (verb, file, args) = (
        metadata::wide(verb),
        metadata::wide(file),
        metadata::wide(args),
    );
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_INVOKEIDLIST | SEE_MASK_FLAG_NO_UI,
        lpVerb: verb.as_ptr(),
        lpFile: file.as_ptr(),
        lpParameters: if args.len() > 1 {
            args.as_ptr()
        } else {
            ptr::null()
        },
        nShow: SW_SHOWNORMAL,
        ..Default::default()
    };
    checked(unsafe { ShellExecuteExW(&mut info) })
}
pub fn properties(k: ProcessKey) -> io::Result<()> {
    shell("properties", &executable(k)?, "")
}

pub fn end_tree(root: ProcessKey) -> io::Result<()> {
    // Hold every validated handle until completion. An exited parent's recycled PID cannot
    // adopt older unrelated descendants, and permissions are checked before any changes.
    let root_handle = mutable(root, PROCESS_TERMINATE)?;
    let mut children = HashMap::<u32, Vec<u32>>::new();
    for entry in entries()? {
        children
            .entry(entry.th32ParentProcessID)
            .or_default()
            .push(entry.th32ProcessID);
    }
    let mut tree = vec![(root, root_handle)];
    let mut seen = HashSet::from([root.pid]);
    let mut index = 0;
    while index < tree.len() {
        let parent = tree[index].0;
        for &pid in children.get(&parent.pid).into_iter().flatten() {
            if !seen.insert(pid) {
                continue;
            }
            let h = match open_process(pid, PROCESS_QUERY_LIMITED_INFORMATION) {
                Ok(h) => h,
                Err(e) if e.raw_os_error() == Some(87) => continue,
                Err(e) => return Err(e),
            };
            let created = process_times(&h)?.created_at;
            if parent.created_at.is_some_and(|t| t > created) {
                continue;
            }
            let key = ProcessKey {
                pid,
                created_at: Some(created),
            };
            tree.push((key, mutable(key, PROCESS_TERMINATE)?));
        }
        index += 1;
    }
    for (_, h) in tree.into_iter().rev() {
        let mut status = 0;
        checked(unsafe { GetExitCodeProcess(h.as_raw_handle(), &mut status) })?;
        if status == 259 {
            checked(unsafe { TerminateProcess(h.as_raw_handle(), 1) })?;
        }
    }
    Ok(())
}
