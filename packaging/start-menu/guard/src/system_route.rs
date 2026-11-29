use super::{Slot, directory};
use std::{
    ffi::{OsStr, OsString},
    os::windows::ffi::OsStringExt,
    ptr,
};
use windows_sys::{
    Win32::{
        Foundation::{
            ERROR_FILE_NOT_FOUND, ERROR_INSTALL_FAILURE, ERROR_MORE_DATA, ERROR_PATH_NOT_FOUND,
        },
        System::{ApplicationInstallationAndServicing::*, Registry::*},
    },
    core::w,
};

const KEY: &str =
    r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\taskmgr.exe";
const TARGET: &str = r"TM Task Manager\task-manager.exe";
const ARG: &str = "--system-task-manager";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn inspect(expected: &OsStr) -> Result<(Slot, bool), u32> {
    let key = wide(KEY);
    let read = |name, ty, data, size| unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            name,
            RRF_RT_ANY | RRF_NOEXPAND | RRF_SUBKEY_WOW6464KEY,
            ty,
            data,
            size,
        )
    };
    let filtered = match read(
        w!("UseFilter"),
        ptr::null_mut(),
        ptr::null_mut(),
        ptr::null_mut(),
    ) {
        0 => true,
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => false,
        rc => return Err(rc),
    };
    let mut value = vec![0u16; 32768];
    let mut size = (value.len() * 2) as u32;
    let mut ty = 0;
    let slot = match read(
        w!("Debugger"),
        &mut ty,
        value.as_mut_ptr().cast(),
        &mut size,
    ) {
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Slot::Free,
        ERROR_MORE_DATA => Slot::Foreign,
        0 if ty == REG_SZ && size >= 2 && size % 2 == 0 => {
            let text = &value[..size as usize / 2];
            if text.last() == Some(&0)
                && OsString::from_wide(&text[..text.len() - 1]).eq_ignore_ascii_case(expected)
            {
                Slot::Ours
            } else {
                Slot::Foreign
            }
        }
        0 => Slot::Foreign,
        rc => return Err(rc),
    };
    Ok((slot, filtered))
}

#[derive(Debug, PartialEq, Eq)]
enum Plan {
    Leave,
    Register,
    RemoveOnRepair,
    Conflict,
}

fn plan(slot: Slot, filtered: bool, uninstall: bool, choice: Option<bool>) -> Plan {
    if uninstall {
        // On removal MSI deletes Registry rows instead of writing them.
        return if slot == Slot::Ours {
            Plan::Register
        } else {
            Plan::Leave
        };
    }
    match (choice, slot) {
        (Some(false), Slot::Ours) => Plan::RemoveOnRepair,
        (Some(true), Slot::Foreign) => Plan::Conflict,
        (Some(true), _) if filtered => Plan::Conflict,
        (Some(true), _) | (None, Slot::Ours) => Plan::Register,
        _ => Plan::Leave,
    }
}

struct Handle(MSIHANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            MsiCloseHandle(self.0);
        }
    }
}

fn schedule(session: MSIHANDLE, plan: Plan) -> u32 {
    let sql = match plan {
        Plan::Leave => return 0,
        Plan::Conflict => {
            return unsafe { MsiSetPropertyW(session, w!("TmRouteConflict"), w!("1")) };
        }
        Plan::Register => format!(
            "INSERT INTO `Registry` (`Registry`,`Root`,`Key`,`Name`,`Value`,`Component_`) \
             VALUES ('TMSystemRoute',2,'{KEY}','Debugger','\"[#TaskManager]\" {ARG}','App') TEMPORARY"
        ),
        Plan::RemoveOnRepair => format!(
            "INSERT INTO `RemoveRegistry` (`RemoveRegistry`,`Root`,`Key`,`Name`,`Component_`) \
             VALUES ('TMSystemRoute',2,'{KEY}','Debugger','App') TEMPORARY"
        ),
    };
    unsafe {
        let db = Handle(MsiGetActiveDatabase(session));
        let mut view = 0;
        let rc = MsiDatabaseOpenViewW(db.0, wide(&sql).as_ptr(), &mut view);
        if rc != 0 {
            return rc;
        }
        let view = Handle(view);
        MsiViewExecute(view.0, 0)
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn PlanSystemTaskManager(session: MSIHANDLE) -> u32 {
    let mut choice = [0u16; 2];
    let mut size = choice.len() as u32;
    let rc = unsafe {
        MsiGetPropertyW(
            session,
            w!("TM_SYSTEM_CHOICE"),
            choice.as_mut_ptr(),
            &mut size,
        )
    };
    if rc != 0 {
        return rc;
    }
    let choice = match &choice[..size as usize] {
        [] => None, // Direct MSI maintenance preserves an existing choice.
        [digit] if *digit == u16::from(b'0') => Some(false),
        [digit] if *digit == u16::from(b'1') => Some(true),
        _ => return ERROR_INSTALL_FAILURE,
    };
    let target = match directory(session, w!("ProgramFiles64Folder")) {
        Ok(dir) => dir.join(TARGET),
        Err(rc) => return rc,
    };
    let mut command = OsString::from("\"");
    command.push(&target);
    command.push(format!("\" {ARG}"));
    let (slot, filtered) = match inspect(&command) {
        Ok(s) => s,
        Err(rc) => return rc,
    };
    let uninstall =
        unsafe { MsiEvaluateConditionW(session, w!("REMOVE~=\"ALL\"")) } == MSICONDITION_TRUE;
    let action = plan(slot, filtered, uninstall, choice);
    if action == Plan::Register && !uninstall {
        let installed = match directory(session, w!("AppDir")) {
            Ok(dir) => dir.join("task-manager.exe"),
            Err(rc) => return rc,
        };
        if !installed
            .as_os_str()
            .eq_ignore_ascii_case(target.as_os_str())
        {
            return ERROR_INSTALL_FAILURE;
        }
    }
    schedule(session, action)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn first_install_needs_consent_and_repairs_keep_the_current_route() {
        assert_eq!(plan(Slot::Free, false, false, None), Plan::Leave);
        assert_eq!(plan(Slot::Free, false, false, Some(false)), Plan::Leave);
        assert_eq!(plan(Slot::Free, false, false, Some(true)), Plan::Register);
        assert_eq!(plan(Slot::Ours, false, false, None), Plan::Register);
        assert_eq!(
            plan(Slot::Ours, false, false, Some(false)),
            Plan::RemoveOnRepair
        );
    }
    #[test]
    fn conflicts_are_preserved_including_on_uninstall() {
        assert_eq!(
            plan(Slot::Foreign, false, false, Some(true)),
            Plan::Conflict
        );
        assert_eq!(plan(Slot::Free, true, false, Some(true)), Plan::Conflict);
        for choice in [None, Some(false), Some(true)] {
            assert_eq!(plan(Slot::Foreign, false, true, choice), Plan::Leave);
            assert_eq!(plan(Slot::Ours, true, true, choice), Plan::Register);
        }
    }
}
