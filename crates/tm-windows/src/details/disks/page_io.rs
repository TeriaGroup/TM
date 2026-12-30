use crate::performance::paging::{FileRate, IoStatus, Paging};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    time::Duration,
};
use windows_sys::Win32::System::Diagnostics::Etw::*;

#[derive(Default)]
pub(super) struct PageIo {
    // Only the active page files are retained; no log of other filenames.
    aliases: BTreeMap<String, String>,
    objects: HashMap<usize, String>,
    previous: BTreeSet<String>,
    transfers: BTreeMap<String, [[u64; 2]; 2]>, // [direction][bytes, completions]
    invalid: bool,
}
fn resolve_alias<'a>(aliases: &'a BTreeMap<String, String>, path: &str) -> Option<&'a String> {
    if path.is_ascii() {
        aliases
            .iter()
            .find(|(alias, _)| alias.eq_ignore_ascii_case(path))
            .map(|(_, canonical)| canonical)
    } else if aliases.keys().any(|k| !k.is_ascii()) {
        aliases.get(&path.to_lowercase())
    } else {
        None
    }
}

impl PageIo {
    pub fn watch(&mut self, p: &Paging) -> bool {
        let mut aliases = BTreeMap::new();
        for f in p.files.iter().flatten() {
            for alias in std::iter::once(&f.path).chain(f.nt_path.iter()) {
                aliases.insert(alias.to_lowercase(), f.path.clone());
            }
        }
        if aliases == self.aliases {
            return false;
        }
        *self = Self {
            aliases,
            ..Default::default()
        };
        true
    }
    pub fn name(&mut self, op: u8, object: usize, path: &str) {
        if object == 0 {
            return;
        }
        let path = path
            .strip_prefix(r"\??\")
            .unwrap_or(path)
            .trim_end_matches('\0');
        let mapped = (op != 35)
            .then(|| resolve_alias(&self.aliases, path))
            .flatten();
        if self.objects.get(&object) == mapped {
            return;
        }
        if let Some(old) = self.objects.remove(&object) {
            self.previous.remove(&old);
            self.transfers.remove(&old);
        }
        if let Some(name) = mapped {
            self.objects.insert(object, name.clone());
        }
    }
    pub fn transfer(&mut self, op: u8, object: usize, size: u32) -> bool {
        let Some(name) = self.objects.get(&object) else {
            return false;
        };
        let i = match op {
            10 => 0,
            11 => 1,
            _ => return false,
        };
        let entry = &mut self.transfers.entry(name.clone()).or_default()[i];
        entry[0] = entry[0].saturating_add(u64::from(size));
        entry[1] = entry[1].saturating_add(1);
        true
    }
    pub fn bad_event(&mut self) {
        self.invalid = true;
    }
    pub fn finish(&mut self, p: &mut Paging, elapsed: Option<Duration>, continuous: bool) {
        let current: BTreeSet<_> = self.objects.values().cloned().collect();
        let transfers = std::mem::take(&mut self.transfers);
        for f in p.files.iter_mut().flatten() {
            f.rate = None;
        }
        let old = std::mem::replace(&mut self.previous, current);
        let invalid = std::mem::take(&mut self.invalid);
        if !continuous || invalid {
            // A lost filename/delete event invalidates object identity as well as counts.
            self.objects.clear();
            self.previous.clear();
            p.io = IoStatus::Incomplete;
            return;
        }
        p.io = IoStatus::Waiting;
        let Some(dt) = elapsed
            .filter(|d| *d <= crate::performance::paging::MAX_RATE_GAP)
            .map(|d| d.as_secs_f64())
            .filter(|d| *d > 0.)
        else {
            return;
        };
        let Some(files) = p.files.as_mut().filter(|v| !v.is_empty()) else {
            return;
        };
        for file in files.iter_mut() {
            if self.previous.contains(&file.path) && old.contains(&file.path) {
                let [[r, ro], [w, wo]] = transfers.get(&file.path).copied().unwrap_or_default();
                file.rate = Some(FileRate {
                    read: r as f64 / dt,
                    write: w as f64 / dt,
                    read_ops: ro as f64 / dt,
                    write_ops: wo as f64 / dt,
                });
            }
        }
        if files.iter().all(|f| f.rate.is_some()) {
            p.io = IoStatus::Live;
        } else if files.iter().any(|f| f.rate.is_some()) {
            p.io = IoStatus::Partial;
        }
    }
}

pub(super) fn trace_stats(name: &[u16]) -> Option<(CONTROLTRACE_HANDLE, (u32, u32))> {
    // Query only our live session. The SDK appends the logger/file strings to this struct.
    let mut buf = [0u64; 1024];
    let p = buf.as_mut_ptr().cast::<EVENT_TRACE_PROPERTIES>();
    unsafe {
        (*p).Wnode.BufferSize = size_of_val(&buf) as u32;
        (*p).LoggerNameOffset = size_of::<EVENT_TRACE_PROPERTIES>() as u32;
        (*p).LogFileNameOffset = (*p).LoggerNameOffset + 2048;
        (ControlTraceW(
            CONTROLTRACE_HANDLE::default(),
            name.as_ptr(),
            p,
            EVENT_TRACE_CONTROL_QUERY,
        ) == 0)
            .then(|| {
                (
                    CONTROLTRACE_HANDLE {
                        Value: (*p).Wnode.Anonymous1.HistoricalContext,
                    },
                    ((*p).EventsLost, (*p).RealTimeBuffersLost),
                )
            })
    }
}
pub(super) fn request_names(handle: CONTROLTRACE_HANDLE) {
    // A page file normally predates the trace. Ask KernelRundown to emit FileIo/36
    // on this session, after the consumer opened. Timeout 0 does not wait for rundown.
    const RUNDOWN: windows_sys::core::GUID =
        windows_sys::core::GUID::from_u128(0x3b9c9951_3480_4220_9377_9c8e5184f5cd);
    if handle.Value != 0 {
        unsafe {
            EnableTraceEx2(
                handle,
                &RUNDOWN,
                EVENT_CONTROL_CODE_ENABLE_PROVIDER,
                0,
                0x10,
                0,
                0,
                std::ptr::null(),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::performance::paging::PageFile;
    #[test]
    fn only_bound_active_files_get_a_rate_and_loss_invalidates_identity() {
        let file = |p: &str, n: &str| PageFile {
            path: p.into(),
            nt_path: Some(n.into()),
            disks: None,
            policy: None,
            size: 8192,
            used: 0,
            peak: 0,
            rate: None,
        };
        let mut p = Paging {
            files: Some(vec![
                file(r"C:\pagefile.sys", r"\Device\V1\pagefile.sys"),
                file(r"D:\pagefile.sys", r"\Device\V2\pagefile.sys"),
            ]),
            ..Default::default()
        };
        let mut s = PageIo::default();
        s.watch(&p);
        s.name(0, 1, r"\Device\V1\PAGEFILE.sys");
        s.name(32, 2, r"\Device\V2\pagefile.sys");
        s.name(0, 3, r"\Device\V3\pagefile.sys");
        s.name(0, 4, r"\Device\V1\foo.dll");
        s.finish(&mut p, None, true);
        assert!(p.rates().is_none());
        s.transfer(10, 1, 8192);
        s.transfer(11, 2, 4096);
        s.transfer(10, 3, 16384);
        s.transfer(11, 4, 9999);
        s.finish(&mut p, Some(Duration::from_secs(2)), true);
        assert_eq!(
            p.rates(),
            Some(FileRate {
                read: 4096.,
                write: 2048.,
                read_ops: 0.5,
                write_ops: 0.5
            })
        );
        s.finish(&mut p, Some(Duration::from_secs(1)), true);
        assert_eq!(p.rates(), Some(FileRate::default()));
        for f in p.files.as_mut().unwrap() {
            f.rate = None;
        }
        s.name(35, 1, "");
        s.name(32, 1, r"C:\other.bin");
        s.finish(&mut p, Some(Duration::from_secs(1)), true);
        assert!(p.rates().is_none());
        s.finish(&mut p, Some(Duration::from_secs(1)), false);
        assert_eq!(p.io, IoStatus::Incomplete);
        assert!(s.objects.is_empty());
    }

    #[test]
    fn resolve_alias_handles_ascii_mixed_case_non_ascii_and_misses() {
        let file = |p: &str, n: &str| PageFile {
            path: p.into(),
            nt_path: Some(n.into()),
            disks: None,
            policy: None,
            size: 8192,
            used: 0,
            peak: 0,
            rate: None,
        };
        let p = Paging {
            files: Some(vec![
                file(r"C:\pagefile.sys", r"\Device\HarddiskVolume1\pagefile.sys"),
                file(
                    r"D:\Файл\pagefile.sys",
                    r"\Device\HarddiskVolume2\Файл\pagefile.sys",
                ),
            ]),
            ..Default::default()
        };
        let mut s = PageIo::default();
        s.watch(&p);
        assert_eq!(
            resolve_alias(&s.aliases, r"\DEVICE\harddiskvolume1\PAGEFILE.SYS").map(String::as_str),
            Some(r"C:\pagefile.sys")
        );
        assert_eq!(
            resolve_alias(&s.aliases, r"c:\PageFile.Sys").map(String::as_str),
            Some(r"C:\pagefile.sys")
        );
        assert_eq!(
            resolve_alias(&s.aliases, r"d:\файл\PAGEFILE.sys").map(String::as_str),
            Some(r"D:\Файл\pagefile.sys")
        );
        assert!(resolve_alias(&s.aliases, r"C:\Windows\System32\ntdll.dll").is_none());
        assert!(resolve_alias(&s.aliases, r"D:\другой\pagefile.sys").is_none());
    }
}
