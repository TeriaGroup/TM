//! One read-only process snapshot, including processes we cannot open. Only
//! validated, in-buffer data is read; no thread addresses or process contents are used.
use super::activity::Counts;
use std::{
    ffi::c_void,
    mem::{offset_of, size_of},
    sync::OnceLock,
};
use tm_core::ProcessKey;
use windows_sys::{
    Win32::System::{
        LibraryLoader::{GetModuleHandleW, GetProcAddress},
        WindowsProgramming::{
            SYSTEM_PROCESS_INFORMATION as Header, SYSTEM_THREAD_INFORMATION as Thread,
        },
    },
    core::{s, w},
};
type Query = unsafe extern "system" fn(i32, *mut c_void, u32, *mut u32) -> i32;
const MAX_BYTES: usize = 64 * 1024 * 1024;
#[derive(Default)]
pub(super) struct Seed {
    pub pid: u32,
    pub parent: u32,
    pub threads: u32,
    pub priority: i32,
    pub name: String,
    pub stats: Option<Stats>,
}
pub(super) struct Stats {
    pub created: Option<u64>,
    pub kernel: Option<u64>,
    pub user: Option<u64>,
    pub private_ws: Option<u64>,
    pub working_set: u64,
    pub peak_ws: u64,
    pub commit: u64,
    pub peak_commit: u64,
    pub faults: u32,
    pub paged: u64,
    pub nonpaged: u64,
    pub session: u32,
    pub handles: u32,
    pub disk: Option<Counts>,
    pub io: Option<Counts>,
}
#[derive(Default)]
pub(super) struct Reader {
    buffer: Vec<u64>,
    self_stamp: Option<u64>,
}
impl Reader {
    pub fn read(&mut self) -> Option<Vec<Seed>> {
        self.read_with_threads(|_, _| {})
    }
    pub(super) fn read_with_threads(
        &mut self,
        observe: impl FnMut(ProcessKey, &[u8]),
    ) -> Option<Vec<Seed>> {
        // Microsoft recommends resolving this optional API at runtime.
        static QUERY: OnceLock<Option<Query>> = OnceLock::new();
        let query = (*QUERY.get_or_init(|| unsafe {
            let lib = GetModuleHandleW(w!("ntdll.dll"));
            if lib.is_null() {
                return None;
            }
            let p = GetProcAddress(lib, s!("NtQuerySystemInformation"))?;
            Some(std::mem::transmute::<
                unsafe extern "system" fn() -> isize,
                Query,
            >(p))
        }))?;
        if self.buffer.is_empty() {
            self.buffer.resize(131072, 0);
        }
        for _ in 0..5 {
            let len = self.buffer.len() * 8;
            let mut used = 0;
            let status =
                unsafe { query(5, self.buffer.as_mut_ptr().cast(), len as u32, &mut used) };
            if status as u32 == 0xc0000004 || status as u32 == 0xc0000023 {
                let next = (used as usize).checked_add(65536)?.max(len * 2);
                if next > MAX_BYTES {
                    return None;
                }
                self.buffer.resize(next.div_ceil(8), 0);
                continue;
            }
            if status != 0 || used == 0 || used as usize > len {
                return None;
            }
            let bytes = unsafe {
                std::slice::from_raw_parts(self.buffer.as_ptr().cast::<u8>(), used as usize)
            };
            let rows = parse_with_threads(bytes, observe)?;
            let me = std::process::id();
            let expected = match self.self_stamp {
                Some(v) => v,
                None => {
                    let handle = crate::open_process(
                        me,
                        windows_sys::Win32::System::Threading::PROCESS_QUERY_LIMITED_INFORMATION,
                    )
                    .ok()?;
                    let v = crate::process_times(&handle).ok()?.created_at;
                    self.self_stamp = Some(v);
                    v
                }
            };
            let stamp = rows.iter().find(|r| r.pid == me)?.stats.as_ref()?.created;
            return (stamp == Some(expected)).then_some(rows);
        }
        None
    }
}
fn word64(buf: &[u8], offset: usize) -> Option<u64> {
    Some(u64::from_le_bytes(*buf.get(offset..)?.first_chunk()?))
}
fn count(buf: &[u8], at: usize) -> Option<u64> {
    word64(buf, at).filter(|n| *n <= i64::MAX as u64)
}
fn disk_extension(bytes: &[u8]) -> Option<Counts> {
    // Only the initial PROCESS_DISK_COUNTERS is needed, not the variable
    // energy/security data which follows. Older versions may not have it.
    bytes.get(..40)?;
    let c = Counts {
        read: word64(bytes, 0)?,
        write: word64(bytes, 8)?,
        reads: word64(bytes, 16)?,
        writes: word64(bytes, 24)?,
    };
    ((c.read == 0 || c.reads != 0) && (c.write == 0 || c.writes != 0)).then_some(c)
}
#[cfg(test)]
fn parse(bytes: &[u8]) -> Option<Vec<Seed>> {
    parse_with_threads(bytes, |_, _| {})
}
fn parse_with_threads(
    bytes: &[u8],
    mut observe: impl FnMut(ProcessKey, &[u8]),
) -> Option<Vec<Seed>> {
    let base = bytes.as_ptr() as usize;
    let mut rows = Vec::new();
    let mut offset = 0usize;
    let mut has_disk_activity = false;
    loop {
        let rest = bytes.get(offset..)?;
        let h = unsafe {
            rest.get(..size_of::<Header>())?
                .as_ptr()
                .cast::<Header>()
                .read_unaligned()
        };
        let len = if h.NextEntryOffset == 0 {
            rest.len()
        } else {
            h.NextEntryOffset as usize
        };
        let record = rest.get(..len)?;
        let ext = size_of::<Header>()
            .checked_add((h.NumberOfThreads as usize).checked_mul(size_of::<Thread>())?)?;
        if ext > len {
            return None;
        }
        let (name, name_at) = if h.ImageName.Length == 0 {
            (String::new(), len)
        } else {
            let n = usize::from(h.ImageName.Length);
            if !n.is_multiple_of(2) || h.ImageName.Length > h.ImageName.MaximumLength {
                return None;
            }
            let pos = (h.ImageName.Buffer as usize).checked_sub(base.checked_add(offset)?)?;
            if pos < ext {
                return None;
            }
            let text = record.get(pos..pos.checked_add(n)?)?;
            let words: Vec<_> = text
                .chunks_exact(2)
                .map(|v| u16::from_le_bytes([v[0], v[1]]))
                .take_while(|n| *n != 0)
                .collect();
            (String::from_utf16_lossy(&words), pos)
        };
        let disk = disk_extension(record.get(ext..name_at)?);
        has_disk_activity |= disk.is_some_and(|v| v.bytes() > 0);
        // The Windows 10/11 layout of the SDK's reserved prefixes is the
        // SYSTEM_PROCESS_INFORMATION layout published in the phnt headers.
        let stamp = count(&h.Reserved1, 24).filter(|n| *n > 0);
        let pid = u32::try_from(h.UniqueProcessId as usize).ok()?;
        observe(
            ProcessKey {
                pid,
                created_at: stamp,
            },
            &record[size_of::<Header>()..ext],
        );
        let io_bytes = record.get(offset_of!(Header, Reserved7)..)?;
        let io = (|| {
            Some(Counts {
                reads: count(io_bytes, 0)?,
                writes: count(io_bytes, 8)?,
                read: count(io_bytes, 24)?,
                write: count(io_bytes, 32)?,
            })
        })();
        rows.push(Seed {
            pid,
            parent: u32::try_from(h.Reserved2 as usize).ok()?,
            threads: h.NumberOfThreads,
            priority: h.BasePriority,
            name,
            stats: Some(Stats {
                created: stamp,
                kernel: count(&h.Reserved1, 40),
                user: count(&h.Reserved1, 32),
                private_ws: count(&h.Reserved1, 0),
                working_set: h.WorkingSetSize as u64,
                peak_ws: h.PeakWorkingSetSize as u64,
                commit: h.PrivatePageCount as u64,
                peak_commit: h.PeakPagefileUsage as u64,
                faults: h.Reserved4,
                paged: h.QuotaPagedPoolUsage as u64,
                nonpaged: h.QuotaNonPagedPoolUsage as u64,
                handles: h.HandleCount,
                session: h.SessionId,
                io,
                disk,
            }),
        });
        if h.NextEntryOffset == 0 {
            break;
        }
        offset = offset.checked_add(len)?;
    }
    // Some systems do not collect physical disk counters at all. Uniform
    // untouched extensions aren't evidence every process did zero I/O.
    if !has_disk_activity {
        for r in &mut rows {
            r.stats.as_mut()?.disk = None;
        }
    }
    Some(rows)
}
#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(disk: bool) -> Vec<u8> {
        let ext = size_of::<Header>() + size_of::<Thread>();
        let name = ext + if disk { 40 } else { 0 };
        let mut buf = vec![0u8; name + 8];
        let mut write = |at: usize, b: &[u8]| buf[at..at + b.len()].copy_from_slice(b);
        write(offset_of!(Header, NumberOfThreads), &1u32.to_le_bytes());
        write(offset_of!(Header, UniqueProcessId), &77usize.to_le_bytes());
        write(offset_of!(Header, Reserved1) + 24, &123u64.to_le_bytes());
        write(offset_of!(Header, ImageName), &[8, 0, 8, 0]);
        if disk {
            write(ext, &4096u64.to_le_bytes());
            write(ext + 16, &1u64.to_le_bytes());
        }
        write(name, &[b't', 0, b'e', 0, b's', 0, b't', 0]);
        let p = buf.as_ptr() as usize + name;
        let at = offset_of!(Header, ImageName)
            + offset_of!(windows_sys::Win32::Foundation::UNICODE_STRING, Buffer);
        buf[at..at + size_of::<usize>()].copy_from_slice(&p.to_le_bytes());
        buf
    }
    #[test]
    fn physical_counters_start_after_thread_array_and_before_the_image_name() {
        let buf = fixture(true);
        let r = parse(&buf).unwrap().pop().unwrap();
        assert_eq!(r.name, "test");
        let s = r.stats.unwrap();
        assert_eq!(s.created, Some(123));
        assert_eq!(s.disk.unwrap().read, 4096);
        assert!(
            parse(&fixture(false)).unwrap()[0]
                .stats
                .as_ref()
                .unwrap()
                .disk
                .is_none()
        );
        let mut empty = fixture(true);
        let ext = size_of::<Header>() + size_of::<Thread>();
        empty[ext..ext + 40].fill(0);
        assert!(
            parse(&empty).unwrap()[0]
                .stats
                .as_ref()
                .unwrap()
                .disk
                .is_none()
        );
    }
    #[test]
    fn refuses_truncated_chain_and_out_of_record_names() {
        let mut buf = fixture(true);
        assert!(parse(&buf[..size_of::<Header>() - 1]).is_none());
        buf[..4].copy_from_slice(&8u32.to_le_bytes());
        assert!(parse(&buf).is_none());
        buf[..4].fill(0);
        let at = offset_of!(Header, ImageName)
            + offset_of!(windows_sys::Win32::Foundation::UNICODE_STRING, Buffer);
        buf[at..at + size_of::<usize>()].fill(0xff);
        assert!(parse(&buf).is_none());
    }
}
