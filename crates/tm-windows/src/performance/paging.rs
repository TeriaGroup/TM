//! Live page-file metadata. A configured file, a committed byte and a disk transfer
//! are three different things. Keep their sources separate all the way to the UI.
use super::{Resource, Series, Unit, extra::volume_disks, wide_text};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::c_void,
};
use windows_sys::Win32::{
    Storage::FileSystem::{GetLogicalDrives, QueryDosDeviceW},
    System::{
        ProcessStatus::*,
        SystemInformation::{GetSystemInfo, SYSTEM_INFO},
    },
};
use winreg::{RegKey, enums::HKEY_LOCAL_MACHINE};

// The slowest regular refresh is four seconds; don't turn a pause into a live rate.
pub(crate) const MAX_RATE_GAP: std::time::Duration = std::time::Duration::from_secs(10);

#[derive(Clone, Debug, Default)]
pub struct GpuMemory {
    pub name: String,
    pub integrated: Option<bool>,
    pub dedicated_system: Option<u64>,
    pub dedicated_video: u64,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FileRate {
    pub read: f64,
    pub write: f64,
    pub read_ops: f64,
    pub write_ops: f64,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum IoStatus {
    #[default]
    Unavailable,
    Waiting,
    Partial,
    Live,
    Incomplete,
}
#[derive(Clone, Debug)]
pub struct PageFile {
    pub path: String,
    pub(crate) nt_path: Option<String>,
    pub disks: Option<BTreeSet<u32>>,
    pub policy: Option<String>,
    pub size: u64,
    pub used: u64,
    pub peak: u64,
    pub rate: Option<FileRate>,
}
/// Per-process kernel working-set page classification from `QueryWorkingSetEx`.
/// `backed_out` counts committed private pages whose PTE location is
/// `MemoryLocationPagefile` (which includes both Windows Memory Compression
/// store pages and pages written to `pagefile.sys`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ProcessPageBreakdown {
    pub active_ram: u64,
    pub standby_ram: u64,
    pub backed_out: u64,
    pub reserve: u64,
}
#[derive(Clone, Debug)]
pub struct ProcessMemory {
    pub name: String,
    pub key: tm_core::ProcessKey,
    pub commit: Option<u64>,
    pub private_ws: Option<u64>,
    /// Confirmed page-file completions issued by this process in the last interval.
    pub page_io: Option<FileRate>,
    /// Exact kernel working-set classification for committed private pages.
    pub breakdown: Option<ProcessPageBreakdown>,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CompressionStore {
    pub ram_used: u64,
    pub original_bytes: u64,
    pub compressed_bytes: u64,
    pub unique_original_bytes: u64,
}
impl CompressionStore {
    pub fn saved_ram(&self) -> u64 {
        self.original_bytes.saturating_sub(self.ram_used)
    }
    pub fn ratio(&self) -> Option<f64> {
        (self.ram_used > 0 && self.original_bytes > 0)
            .then(|| self.original_bytes as f64 / self.ram_used as f64)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Paging {
    /// None = query failed; Some([]) = enumeration succeeded and no file is active.
    pub files: Option<Vec<PageFile>>,
    pub page_size: u64,
    pub commit: Option<u64>,
    pub limit: Option<u64>,
    pub peak_commit: Option<u64>,
    /// Resident RAM occupied by Windows Memory Compression (stays in RAM, not on disk).
    pub compressed_ram: Option<u64>,
    /// Detailed system-wide Windows Store Manager compression statistics.
    pub compression: Option<CompressionStore>,
    pub gpus: Vec<GpuMemory>,
    pub io: IoStatus,
    pub service_io: bool,
    /// Duration measured by the ETW collector, not the UI refresh period.
    pub io_interval: Option<std::time::Duration>,
    pub publication_ms: Option<u64>,
    pub processes: Vec<ProcessMemory>,
}
impl Paging {
    /// Traffic not attributed to a validated issuing process. System is an issuer, too.
    pub fn unattributed(&self, total: FileRate) -> Option<FileRate> {
        let mut rest = total;
        for r in self.processes.iter().filter_map(|p| p.page_io) {
            rest.read -= r.read;
            rest.write -= r.write;
            rest.read_ops -= r.read_ops;
            rest.write_ops -= r.write_ops;
        }
        rest = FileRate {
            read: rest.read.max(0.),
            write: rest.write.max(0.),
            read_ops: rest.read_ops.max(0.),
            write_ops: rest.write_ops.max(0.),
        };
        (rest.read > 0.5 || rest.write > 0.5).then_some(rest)
    }
    pub fn totals(&self) -> Option<(u64, u64)> {
        self.files
            .as_ref()?
            .iter()
            .try_fold((0u64, 0u64), |(used, size), f| {
                Some((used.checked_add(f.used)?, size.checked_add(f.size)?))
            })
    }
    pub fn rates(&self) -> Option<FileRate> {
        let files = self.files.as_ref()?;
        if files.is_empty() {
            return None;
        }
        files.iter().try_fold(FileRate::default(), |mut sum, f| {
            let r = f.rate?;
            sum.read += r.read;
            sum.write += r.write;
            sum.read_ops += r.read_ops;
            sum.write_ops += r.write_ops;
            Some(sum)
        })
    }
    pub(super) fn on_disk(&self, index: u32) -> Option<bool> {
        let files = self.files.as_ref()?;
        if files
            .iter()
            .any(|f| f.disks.as_ref().is_some_and(|d| d.contains(&index)))
        {
            Some(true)
        } else {
            files.iter().all(|f| f.disks.is_some()).then_some(false)
        }
    }
    pub(super) fn add_series(&self, r: &mut Resource, input: Option<f64>, output: Option<f64>) {
        let totals = self.totals();
        r.series.push(Series::new(
            "pf-used",
            "Занято в файлах подкачки",
            Unit::Bytes,
            totals.map(|v| v.0 as f64),
            totals.map(|v| v.1 as f64).filter(|v| *v > 0.0),
        ));
        for (key, label, rate) in [
            ("pf-read", "Чтение из подкачки", None),
            ("pf-write", "Запись в подкачку", None),
            ("pf-system-in", "Ввод страниц", input),
            ("pf-system-out", "Вывод страниц", output),
        ] {
            r.series.push(Series::new(
                key,
                label,
                Unit::BytesPerSecond,
                rate.filter(|_| self.page_size > 0)
                    .map(|v| v * self.page_size as f64),
                None,
            ));
        }
    }
}

#[derive(Clone)]
struct Location {
    path: String,
    nt: Option<String>,
    disks: Option<BTreeSet<u32>>,
    policy: Option<String>,
}
pub(crate) struct Reader {
    page_size: u64,
    drives: Vec<(String, String)>,
    config: Vec<String>,
    locations: BTreeMap<String, Location>,
}
impl Reader {
    pub fn new() -> Self {
        let mut info = SYSTEM_INFO::default();
        unsafe {
            GetSystemInfo(&mut info);
        }
        let mask = unsafe { GetLogicalDrives() };
        let mut drives = Vec::new();
        for i in 0..26 {
            if mask & (1 << i) == 0 {
                continue;
            }
            let drive = format!("{}:", char::from(b'A' + i));
            let w: Vec<_> = drive.encode_utf16().chain(Some(0)).collect();
            let mut buf = [0u16; 1024];
            if unsafe { QueryDosDeviceW(w.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) } != 0 {
                drives.push((drive, wide_text(&buf)));
            }
        }
        let config = RegKey::predef(HKEY_LOCAL_MACHINE)
            .open_subkey(r"SYSTEM\CurrentControlSet\Control\Session Manager\Memory Management")
            .and_then(|k| k.get_value::<Vec<String>, _>("PagingFiles"))
            .unwrap_or_default();
        Self {
            page_size: u64::from(info.dwPageSize),
            drives,
            config,
            locations: BTreeMap::new(),
        }
    }
    fn locate(&self, raw: &str) -> Location {
        let plain = raw
            .strip_prefix(r"\??\")
            .or_else(|| raw.strip_prefix(r"\\?\"))
            .unwrap_or(raw);
        let mut display = if plain.starts_with("Volume{") {
            format!(r"\\?\{plain}")
        } else {
            plain.to_owned()
        };
        let mut nt = None;
        for (drive, device) in &self.drives {
            if let Some(tail) = path_tail(plain, device) {
                display = format!("{drive}{tail}");
                nt = Some(plain.into());
                break;
            }
        }
        if nt.is_none() && plain.to_ascii_lowercase().starts_with(r"\device\") {
            nt = Some(plain.into());
        }
        if nt.is_none()
            && let Some((mount, volume)) = super::extra::mounted_volume(&display)
            && let Some(tail) = path_tail(&display, mount.trim_end_matches('\\'))
            && let Some(v) = volume.strip_prefix(r"\\?\")
        {
            // A directory mount may point to a different disk than the drive letter.
            let name: Vec<_> = v
                .trim_end_matches('\\')
                .encode_utf16()
                .chain(Some(0))
                .collect();
            let mut target = [0u16; 1024];
            if unsafe { QueryDosDeviceW(name.as_ptr(), target.as_mut_ptr(), target.len() as u32) }
                != 0
            {
                nt = Some(format!("{}{tail}", wide_text(&target)));
            }
        }
        let policy = self
            .config
            .iter()
            .find_map(|s| configured_size(s, &display));
        Location {
            disks: volume_disks(&display),
            path: display,
            nt,
            policy,
        }
    }
    pub fn sample(&mut self, info: Option<PERFORMANCE_INFORMATION>) -> Paging {
        let page_size = self.page_size;
        let pages = |p: usize| (p as u64).checked_mul(page_size).filter(|_| page_size != 0);
        let mut raw = Collected::default();
        let ok = unsafe { EnumPageFilesW(Some(collect), std::ptr::from_mut(&mut raw).cast()) } != 0;
        let ok = ok && !raw.invalid;
        let raw = raw.entries;
        self.locations
            .retain(|path, _| raw.iter().any(|(p, _)| p == path));
        let files = (ok && self.page_size != 0)
            .then(|| {
                raw.into_iter()
                    .map(|(p, v)| {
                        if !self.locations.contains_key(&p) {
                            self.locations.insert(p.clone(), self.locate(&p));
                        }
                        let location = self.locations.get(&p)?;
                        let (size, used) = (pages(v.TotalSize)?, pages(v.TotalInUse)?);
                        if used > size {
                            return None;
                        } // peak may legitimately exceed a subsequently reduced size
                        Some(PageFile {
                            path: location.path.clone(),
                            nt_path: location.nt.clone(),
                            disks: location.disks.clone(),
                            policy: location.policy.clone(),
                            size,
                            used,
                            peak: pages(v.PeakUsage)?,
                            rate: None,
                        })
                    })
                    .collect::<Option<Vec<_>>>()
            })
            .flatten();
        let compression = query_compression_store();
        Paging {
            files,
            page_size: self.page_size,
            commit: info.and_then(|i| pages(i.CommitTotal)),
            limit: info.and_then(|i| pages(i.CommitLimit)),
            peak_commit: info.and_then(|i| pages(i.CommitPeak)),
            compressed_ram: compression.map(|c| c.ram_used),
            compression,
            ..Default::default()
        }
    }
}

const MAX_SANE_BYTES: u64 = 1u64 << 50; // 1 PiB sanity cap

fn sanitize_compression_store(
    ws: u32,
    orig: u64,
    comp: u64,
    unique: u64,
) -> Option<CompressionStore> {
    if orig >= MAX_SANE_BYTES || comp >= MAX_SANE_BYTES || unique >= MAX_SANE_BYTES {
        return None;
    }
    let ws64 = u64::from(ws);
    // SmRequestV2.working_set_size is a 32-bit byte count, so it wraps when the
    // compressed store exceeds 4 GiB. Fall back to `compressed_bytes` if wrapped.
    let ram_used = if ws64 > 0 && (comp < (1u64 << 32) || ws64 >= comp / 2) {
        ws64
    } else {
        comp
    };
    Some(CompressionStore {
        ram_used,
        original_bytes: orig,
        compressed_bytes: comp,
        unique_original_bytes: unique,
    })
}

fn query_compression_store() -> Option<CompressionStore> {
    use std::sync::OnceLock;
    use windows_sys::{
        Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress},
        core::{s, w},
    };

    #[repr(C)]
    struct SystemStoreInformation {
        version: u32,
        store_information_class: u32,
        data: *mut c_void,
        length: u32,
    }
    #[repr(C)]
    struct SmRequestV1 {
        version_and_spare: u32,
        compression_pid: u32,
        working_set_size: u32,
        total_data_compressed: usize,
        total_compressed_size: usize,
        total_unique_data_compressed: usize,
    }
    #[repr(C)]
    struct SmRequestV2 {
        version_and_spare: u32,
        compression_pid: u32,
        working_set_size: u32,
        total_data_compressed: usize,
        total_compressed_size: usize,
        total_unique_data_compressed: usize,
        partition_handle: *mut c_void,
    }
    type NtQuerySystemInformationFn =
        unsafe extern "system" fn(i32, *mut c_void, u32, *mut u32) -> i32;

    static QUERY: OnceLock<Option<NtQuerySystemInformationFn>> = OnceLock::new();
    let query = (*QUERY.get_or_init(|| unsafe {
        let lib = GetModuleHandleW(w!("ntdll.dll"));
        if lib.is_null() {
            return None;
        }
        let proc_addr = GetProcAddress(lib, s!("NtQuerySystemInformation"))?;
        Some(std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            NtQuerySystemInformationFn,
        >(proc_addr))
    }))?;

    const SYSTEM_STORE_INFORMATION_CLASS: i32 = 109;
    const MEM_COMPRESSION_INFO_REQUEST: u32 = 22;

    let sanitize = |ws: u32, orig: usize, comp: usize, unique: usize| -> Option<CompressionStore> {
        sanitize_compression_store(ws, orig as u64, comp as u64, unique as u64)
    };

    unsafe {
        let mut v2 = SmRequestV2 {
            version_and_spare: 4,
            compression_pid: 0,
            working_set_size: 0,
            total_data_compressed: 0,
            total_compressed_size: 0,
            total_unique_data_compressed: 0,
            partition_handle: std::ptr::null_mut(),
        };
        let mut ssi2 = SystemStoreInformation {
            version: 1,
            store_information_class: MEM_COMPRESSION_INFO_REQUEST,
            data: std::ptr::from_mut(&mut v2).cast(),
            length: size_of::<SmRequestV2>() as u32,
        };
        let mut ret = 0u32;
        if query(
            SYSTEM_STORE_INFORMATION_CLASS,
            std::ptr::from_mut(&mut ssi2).cast(),
            size_of::<SystemStoreInformation>() as u32,
            &mut ret,
        ) == 0
        {
            return sanitize(
                v2.working_set_size,
                v2.total_data_compressed,
                v2.total_compressed_size,
                v2.total_unique_data_compressed,
            );
        }

        let mut v1 = SmRequestV1 {
            version_and_spare: 3,
            compression_pid: 0,
            working_set_size: 0,
            total_data_compressed: 0,
            total_compressed_size: 0,
            total_unique_data_compressed: 0,
        };
        let mut ssi1 = SystemStoreInformation {
            version: 1,
            store_information_class: MEM_COMPRESSION_INFO_REQUEST,
            data: std::ptr::from_mut(&mut v1).cast(),
            length: size_of::<SmRequestV1>() as u32,
        };
        if query(
            SYSTEM_STORE_INFORMATION_CLASS,
            std::ptr::from_mut(&mut ssi1).cast(),
            size_of::<SystemStoreInformation>() as u32,
            &mut ret,
        ) == 0
        {
            return sanitize(
                v1.working_set_size,
                v1.total_data_compressed,
                v1.total_compressed_size,
                v1.total_unique_data_compressed,
            );
        }
    }
    None
}
fn path_tail<'a>(path: &'a str, prefix: &str) -> Option<&'a str> {
    let (a, b) = path.split_at_checked(prefix.len())?;
    (a.eq_ignore_ascii_case(prefix) && b.starts_with('\\')).then_some(b)
}
fn configured_size(setting: &str, path: &str) -> Option<String> {
    let s = setting.trim();
    let pair = s.rsplit_once(' ').and_then(|(rest, max)| {
        let (p, min) = rest.trim_end().rsplit_once(' ')?;
        Some((
            p.trim_end(),
            min.parse::<u64>().ok()?,
            max.parse::<u64>().ok()?,
        ))
    });
    let (p, min, max) = pair.unwrap_or((s, 0, 0));
    let p = p.trim_matches('"');
    if !p.eq_ignore_ascii_case(path)
        && !(p.starts_with("?:\\")
            && path.as_bytes().get(1) == Some(&b':')
            && path
                .get(1..)
                .is_some_and(|tail| p[1..].eq_ignore_ascii_case(tail)))
    {
        return None;
    }
    match (min, max) {
        (0, 0) => Some(crate::i18n::tr("По выбору Windows").into()),
        (a, b) if a == b => Some(crate::i18n::fmt_tr(
            "Фиксированный · {0} МиБ",
            &[a.to_string()],
        )),
        (a, b) if a <= b => Some(crate::i18n::fmt_tr(
            "От {0} до {1} МиБ",
            &[a.to_string(), b.to_string()],
        )),
        _ => None,
    }
}
#[derive(Default)]
struct Collected {
    entries: Vec<(String, ENUM_PAGE_FILE_INFORMATION)>,
    invalid: bool,
}
unsafe extern "system" fn collect(
    ctx: *mut c_void,
    info: *mut ENUM_PAGE_FILE_INFORMATION,
    name: *const u16,
) -> i32 {
    if ctx.is_null() {
        return 0;
    }
    unsafe {
        let out = &mut *ctx.cast::<Collected>();
        if info.is_null()
            || name.is_null()
            || (*info).cb < size_of::<ENUM_PAGE_FILE_INFORMATION>() as u32
        {
            out.invalid = true;
            return 0;
        }
        let mut len = 0;
        while len < 32768 && *name.add(len) != 0 {
            len += 1;
        }
        if len == 0 || len == 32768 {
            out.invalid = true;
            return 0;
        }
        out.entries.push((
            String::from_utf16_lossy(std::slice::from_raw_parts(name, len)),
            *info,
        ));
    }
    1
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn config_matches_full_file_and_volume_boundaries() {
        assert!(
            path_tail(
                r"\Device\HarddiskVolume10\pagefile.sys",
                r"\Device\HarddiskVolume1"
            )
            .is_none()
        );
        assert_eq!(
            configured_size(r"?:\pagefile.sys", r"C:\pagefile.sys").as_deref(),
            Some("По выбору Windows")
        );
        assert_eq!(
            configured_size(
                r#""D:\path with spaces\p.sys" 512 1024"#,
                r"D:\path with spaces\p.sys"
            )
            .as_deref(),
            Some("От 512 до 1024 МиБ")
        );
        assert!(configured_size(r"E:\pagefile.sys 0 0", r"C:\pagefile.sys").is_none());
    }
    #[test]
    fn unknown_is_not_disabled_and_one_unresolved_volume_does_not_hide_a_known_host() {
        let mut p = Paging::default();
        assert_eq!(p.totals(), None);
        assert_eq!(p.on_disk(1), None);
        p.files = Some(vec![]);
        assert_eq!(p.totals(), Some((0, 0)));
        assert_eq!(p.on_disk(1), Some(false));
        let f = |size, used, disks| PageFile {
            path: String::new(),
            nt_path: None,
            disks,
            policy: None,
            size,
            used,
            peak: used,
            rate: None,
        };
        p.files = Some(vec![
            f(20480, 8192, Some(BTreeSet::from([1]))),
            f(8192, 4096, None),
        ]);
        assert_eq!(p.totals(), Some((12288, 28672)));
        assert_eq!(p.on_disk(1), Some(true));
        assert_eq!(p.on_disk(2), None);
        assert!(p.rates().is_none());
    }

    #[test]
    fn compression_store_computes_ratio_and_saved_ram_and_queries_live() {
        let store = CompressionStore {
            ram_used: 1024 * 1024 * 1024,
            original_bytes: 3 * 1024 * 1024 * 1024,
            compressed_bytes: 1100 * 1024 * 1024,
            unique_original_bytes: 2800 * 1024 * 1024,
        };
        assert_eq!(store.saved_ram(), 2 * 1024 * 1024 * 1024);
        assert!((store.ratio().unwrap() - 3.0).abs() < 1e-6);

        let empty = CompressionStore::default();
        assert_eq!(empty.saved_ram(), 0);
        assert_eq!(empty.ratio(), None);

        // Must execute safely on the host OS without panicking.
        if let Some(live) = query_compression_store() {
            assert!(live.original_bytes >= live.compressed_bytes || live.ram_used > 0);
        }

        // Guard against 32-bit working_set_size wrap-around when compressed store >= 4 GiB.
        let five_gib = 5u64 * 1024 * 1024 * 1024;
        let wrapped = sanitize_compression_store(
            512 * 1024 * 1024,
            12 * 1024 * 1024 * 1024,
            five_gib,
            10 * 1024 * 1024 * 1024,
        )
        .unwrap();
        assert_eq!(wrapped.ram_used, five_gib);
        // Normal < 4 GiB store prefers reported working_set_size.
        let normal = sanitize_compression_store(
            2 * 1024 * 1024 * 1024,
            6 * 1024 * 1024 * 1024,
            2_300_000_000,
            5 * 1024 * 1024 * 1024,
        )
        .unwrap();
        assert_eq!(normal.ram_used, 2 * 1024 * 1024 * 1024);
        assert!(sanitize_compression_store(0, MAX_SANE_BYTES, 0, 0).is_none());
    }
}
