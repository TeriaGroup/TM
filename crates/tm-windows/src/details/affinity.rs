//! Hard CPU affinity for a live process or for one of its identified threads.
use super::actions::{mutable, verified};
use std::{
    io,
    os::windows::io::{AsRawHandle, OwnedHandle},
};
use tm_core::ProcessKey;
use windows_sys::Win32::{
    Foundation::{ERROR_INSUFFICIENT_BUFFER, WAIT_FAILED, WAIT_TIMEOUT},
    System::{SystemInformation::GROUP_AFFINITY, Threading::*},
};

mod threads;
mod topology;
pub use threads::{ThreadKey, ThreadRow, list_threads};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Target {
    Process(ProcessKey),
    Thread(ThreadKey),
}
impl Target {
    pub fn owner(self) -> ProcessKey {
        match self {
            Self::Process(k) => k,
            Self::Thread(t) => t.owner,
        }
    }
}

/// A bit number has meaning only within its processor group.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct Binding {
    pub group: u16,
    pub mask: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Core {
    pub index: usize,
    pub mask: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Group {
    pub id: u16,
    pub available: usize,
    pub cores: Vec<Core>,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Snapshot {
    pub target: Target,
    /// For a thread on Windows 11 this is the mask in its primary group.
    pub current: Binding,
    pub groups: Vec<Group>,
    pub multiple_system_groups: bool,
    /// Known restrictions; a subsequent write may still be denied by the target's ACL.
    pub read_only: Option<&'static str>,
}
impl Snapshot {
    pub fn group(&self, id: u16) -> Option<&Group> {
        self.groups.iter().find(|g| g.id == id)
    }
    pub fn allows(&self, pair: Binding) -> bool {
        pair.mask != 0
            && self
                .group(pair.group)
                .is_some_and(|g| pair.mask & !g.available == 0)
    }
    pub fn is_change(&self, pair: Binding) -> bool {
        // Even a mask equal to the reported primary mask may narrow an all-groups thread.
        let pin_group = self.multiple_system_groups && matches!(self.target, Target::Thread(_));
        self.allows(pair) && (pair != self.current || pin_group)
    }
}

fn checked(ok: i32) -> io::Result<()> {
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}
fn live(h: &OwnedHandle, what: &str) -> io::Result<()> {
    match unsafe { WaitForSingleObject(h.as_raw_handle(), 0) } {
        WAIT_TIMEOUT => Ok(()),
        WAIT_FAILED => Err(io::Error::last_os_error()),
        _ => Err(io::Error::new(
            io::ErrorKind::NotFound,
            crate::i18n::fmt_tr("{0} уже завершён.", &[what.to_string()]),
        )),
    }
}
fn inconsistent() -> io::Error {
    io::Error::other(crate::i18n::tr(
        "Данные Windows о группах и логических ЦП изменились или неполны. Обновите список.",
    ))
}
fn multi_process() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "У процесса несколько групп ЦП: общую жёсткую маску задать нельзя. Откройте «Потоки процесса…» и выберите поток.",
    )
}

fn process_groups(h: &OwnedHandle) -> io::Result<Vec<u16>> {
    let mut groups = vec![0; 1];
    for _ in 0..4 {
        let mut count = groups.len() as u16;
        if unsafe { GetProcessGroupAffinity(h.as_raw_handle(), &mut count, groups.as_mut_ptr()) }
            != 0
        {
            if count == 0 || usize::from(count) > groups.len() {
                return Err(inconsistent());
            }
            groups.truncate(count.into());
            groups.sort_unstable();
            if groups.windows(2).any(|p| p[0] == p[1]) {
                return Err(inconsistent());
            }
            return Ok(groups);
        }
        let e = io::Error::last_os_error();
        if e.raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER as i32)
            || usize::from(count) <= groups.len()
        {
            return Err(e);
        }
        groups.resize(count.into(), 0);
    }
    Err(inconsistent())
}
fn process_masks(h: &OwnedHandle) -> io::Result<Option<(usize, usize)>> {
    let (mut process, mut system) = (0, 0);
    checked(unsafe { GetProcessAffinityMask(h.as_raw_handle(), &mut process, &mut system) })?;
    // Zero/zero can also occur if explicitly affinitized threads have moved away
    // from the original primary group. A live thread still has a queryable mask.
    if (process, system) == (0, 0) {
        return Ok(None);
    }
    if process == 0 || process & !system != 0 {
        return Err(inconsistent());
    }
    Ok(Some((process, system)))
}
fn thread_binding(h: &OwnedHandle) -> io::Result<Binding> {
    let mut a = GROUP_AFFINITY::default();
    checked(unsafe { GetThreadGroupAffinity(h.as_raw_handle(), &mut a) })?;
    if a.Mask == 0 {
        return Err(inconsistent());
    }
    Ok(Binding {
        group: a.Group,
        mask: a.Mask,
    })
}
fn snapshot(
    target: Target,
    mut topology: Vec<Group>,
    members: &[u16],
    single: Option<(usize, usize)>,
    thread: Option<Binding>,
) -> io::Result<Snapshot> {
    let multiple_system_groups = topology.len() > 1;
    topology.retain(|g| members.contains(&g.id));
    if topology.is_empty() || topology.len() != members.len() {
        return Err(inconsistent());
    }
    if !multiple_system_groups && single.is_none() {
        return Err(inconsistent());
    }
    let current = match (members, single) {
        (&[id], Some((process, system))) => {
            let g = &mut topology[0];
            if system & !g.available != 0 || process == 0 || process & !system != 0 {
                return Err(inconsistent());
            }
            g.available = if thread.is_some() { process } else { system };
            thread.unwrap_or(Binding {
                group: id,
                mask: process,
            })
        }
        _ => thread.ok_or_else(multi_process)?,
    };
    let result = Snapshot {
        target,
        current,
        groups: topology,
        multiple_system_groups,
        read_only: None,
    };
    if !result.allows(current) {
        return Err(inconsistent());
    }
    Ok(result)
}

struct Handles {
    process: OwnedHandle,
    thread: Option<OwnedHandle>,
}
impl Handles {
    fn open(target: Target, write: bool) -> io::Result<Self> {
        let access = PROCESS_SYNCHRONIZE
            | if write && matches!(target, Target::Process(_)) {
                PROCESS_SET_INFORMATION
            } else {
                0
            };
        let process = if write {
            mutable(target.owner(), access)?
        } else {
            verified(target.owner(), access)?
        };
        live(&process, "Процесс")?;
        let thread = match target {
            Target::Process(_) => None,
            Target::Thread(key) => Some(threads::verified_thread(key, write)?),
        };
        Ok(Self { process, thread })
    }
    fn read(&self, target: Target) -> io::Result<Snapshot> {
        let topology = topology::read()?;
        let members = process_groups(&self.process)?;
        if self.thread.is_none() && members.len() != 1 {
            return Err(multi_process());
        }
        let single = if members.len() == 1 {
            process_masks(&self.process)?
        } else {
            None
        };
        let thread = self.thread.as_ref().map(thread_binding).transpose()?;
        let mut model = snapshot(target, topology, &members, single, thread)?;
        let mut critical = 0;
        let pid = target.owner().pid;
        model.read_only = if pid == std::process::id() {
            Some("Сам TM: только просмотр")
        } else if pid <= 4 {
            Some("Системный процесс: только просмотр")
        } else if unsafe { IsProcessCritical(self.process.as_raw_handle(), &mut critical) } == 0 {
            Some("Статус критического процесса недоступен: только просмотр")
        } else if critical != 0 {
            Some("Критический процесс: только просмотр")
        } else {
            None
        };
        live(&self.process, "Процесс")?;
        if let Some(h) = &self.thread {
            live(h, "Поток")?;
        }
        Ok(model)
    }
}
pub fn inspect(target: Target) -> io::Result<Snapshot> {
    Handles::open(target, false)?.read(target)
}

/// Recheck the identity, original selection and available cores on the handles that will be used.
/// Success returns the mask read back from Windows, not the draft submitted by the GUI.
pub fn apply(before: &Snapshot, desired: Binding) -> io::Result<Snapshot> {
    let h = Handles::open(before.target, true)?;
    let current = h.read(before.target)?;
    if let Some(reason) = current.read_only {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, reason));
    }
    if current != *before {
        return Err(io::Error::other(
            "Привязка или доступные ЦП уже изменились. Нажмите «Обновить» и повторите выбор.",
        ));
    }
    if !current.allows(desired) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Выберите хотя бы один доступный логический ЦП в одной группе.",
        ));
    }
    if !current.is_change(desired) {
        return Ok(current);
    }
    if let Some(thread) = &h.thread {
        let a = GROUP_AFFINITY {
            Group: desired.group,
            Mask: desired.mask,
            ..Default::default()
        };
        checked(unsafe {
            SetThreadGroupAffinity(thread.as_raw_handle(), &a, std::ptr::null_mut())
        })?;
    } else {
        checked(unsafe { SetProcessAffinityMask(h.process.as_raw_handle(), desired.mask) })?;
    }
    let result = h.read(before.target).map_err(|e| {
        io::Error::other(crate::i18n::fmt_tr(
            "Windows приняла изменение, но не удалось прочитать результат: {0}",
            &[e.to_string()],
        ))
    })?;
    if result.current != desired {
        return Err(io::Error::other(
            "После применения Windows сообщает другую привязку. Обновите данные.",
        ));
    }
    Ok(result)
}

#[cfg(test)]
mod live_test;
#[cfg(test)]
mod tests;
