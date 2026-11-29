use super::{Resource, pcie::Pcie, pnp::Node, wide_text};
use std::{
    collections::{BTreeSet, HashMap},
    ptr::{null, null_mut},
};
use windows::{Wdk::Graphics::Direct3D::*, Win32::Foundation::LUID};
use windows_sys::Win32::{
    Foundation::*,
    NetworkManagement::WiFi::*,
    Storage::FileSystem::*,
    System::{IO::DeviceIoControl, Ioctl::*, SystemInformation::GetWindowsDirectoryW},
};

mod wddm;
pub(super) struct Kmt {
    handle: u32,
    pci: Option<Node>,
    topology: wddm::Topology,
}
impl Kmt {
    pub(super) fn linked(&self) -> bool {
        self.topology.linked
    }
    pub(super) fn address(&self) -> Option<[u32; 3]> {
        let a = self.query::<D3DKMT_ADAPTERADDRESS>(KMTQAITYPE_ADAPTERADDRESS)?;
        (!self.linked() && a.BusNumber <= 255 && a.DeviceNumber < 32 && a.FunctionNumber < 8)
            .then_some([a.BusNumber, a.DeviceNumber, a.FunctionNumber])
    }
    pub(super) fn profile(&self, out: &mut Vec<super::diagnostics::Fact>) {
        use super::diagnostics::fact;
        if self.linked() {
            return;
        }
        if let Some(gl) = self.query::<D3DKMT_OPENGLINFO>(KMTQAITYPE_UMOPENGLINFO)
            && !wide_text(&gl.UmdOpenGlIcdFileName).trim().is_empty()
        {
            fact(
                out,
                "Технологии",
                "OpenGL",
                "Драйвер OpenGL зарегистрирован",
                "WDDM · ICD адаптера",
            );
        }
        if let Some(i) = self.query::<D3DKMT_ADAPTERREGISTRYINFO>(KMTQAITYPE_ADAPTERREGISTRYINFO) {
            fact(out, "Адаптер", "Тип чипа", wide_text(&i.ChipType), "WDDM");
            fact(
                out,
                "Адаптер",
                "Описание видеопрошивки",
                wide_text(&i.BiosString),
                "WDDM",
            );
        }
        if let Some(c) = self.query::<D3DKMT_ADAPTER_PERFDATACAPS>(KMTQAITYPE_ADAPTERPERFDATA_CAPS)
        {
            for (label, n) in [
                ("Максимум памяти", c.MaxMemoryBandwidth),
                ("Максимум PCIe", c.MaxPCIEBandwidth),
            ] {
                if n > 0 && n != u64::MAX {
                    fact(
                        out,
                        "Пропускная способность по паспорту",
                        label,
                        super::Unit::BytesPerSecond.format(Some(n as f64)),
                        "WDDM · предел драйвера",
                    );
                }
            }
        }
    }
    pub(super) fn selectable_renderer(&self) -> bool {
        // The PCI devnode is absent for linked groups and indirect virtual display nodes.
        self.pci.is_some()
            && self
                .query::<D3DKMT_ADAPTERTYPE>(KMTQAITYPE_ADAPTERTYPE)
                .is_some_and(
                    |ty| unsafe { ty.Anonymous.Value } & (1 | (1 << 2) | (1 << 6) | (1 << 11)) == 1,
                )
    }
    pub fn indirect_display_only(&self) -> bool {
        self.query::<D3DKMT_ADAPTERTYPE>(KMTQAITYPE_ADAPTERTYPE)
            .is_some_and(|ty| display_only(unsafe { ty.Anonymous.Value }))
    }
    pub fn process_local_bytes(&self, pid: u32, physical: u32, cutoff: u64) -> Option<u64> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::Threading::PROCESS_QUERY_INFORMATION;
        let h = crate::open_process(pid, PROCESS_QUERY_INFORMATION).ok()?;
        if crate::process_times(&h).ok()?.created_at > cutoff {
            return None;
        }
        let mut info = D3DKMT_QUERYVIDEOMEMORYINFO {
            hProcess: windows::Win32::Foundation::HANDLE(h.as_raw_handle()),
            hAdapter: self.handle,
            PhysicalAdapterIndex: physical,
            MemorySegmentGroup: D3DKMT_MEMORY_SEGMENT_GROUP_LOCAL,
            ..Default::default()
        };
        unsafe { D3DKMTQueryVideoMemoryInfo(&mut info) }
            .is_ok()
            .then_some(info.CurrentUsage)
    }
    pub fn devnode(&self) -> Option<Node> {
        self.pci
    }
    pub fn open(id: &str) -> Option<Self> {
        let (hi, lo) = id.split_once('_')?;
        let luid = LUID {
            HighPart: u32::from_str_radix(hi.strip_prefix("0x")?, 16).ok()? as i32,
            LowPart: u32::from_str_radix(lo.strip_prefix("0x")?, 16).ok()?,
        };
        let mut args = D3DKMT_OPENADAPTERFROMLUID {
            AdapterLuid: luid,
            ..Default::default()
        };
        if unsafe { D3DKMTOpenAdapterFromLuid(&mut args) }.is_err() {
            return None;
        }
        let mut kmt = Self {
            handle: args.hAdapter,
            pci: None,
            topology: Default::default(),
        };
        kmt.topology = wddm::Topology::read(&kmt, luid);
        if !kmt.topology.linked {
            kmt.pci = kmt.pci_node();
        }
        Some(kmt)
    }
    fn query<T: Default>(&self, kind: KMTQUERYADAPTERINFOTYPE) -> Option<T> {
        let mut data = T::default();
        self.query_into(kind, &mut data).then_some(data)
    }
    fn query_into<T>(&self, kind: KMTQUERYADAPTERINFOTYPE, data: &mut T) -> bool {
        let mut args = D3DKMT_QUERYADAPTERINFO {
            hAdapter: self.handle,
            Type: kind,
            pPrivateDriverData: std::ptr::from_mut(data).cast(),
            PrivateDriverDataSize: size_of::<T>() as u32,
        };
        unsafe { D3DKMTQueryAdapterInfo(&mut args).is_ok() }
    }
    fn pci_node(&self) -> Option<Node> {
        // The hardware key identifies this physical adapter even for identical GPU models.
        let mut key = [0u16; 1024];
        let mut len = key.len() as u32;
        let mut request = D3DKMT_QUERY_PHYSICAL_ADAPTER_PNP_KEY {
            PnPKeyType: D3DKMT_PNP_KEY_HARDWARE,
            pDest: windows::core::PWSTR(key.as_mut_ptr()),
            pCchDest: &mut len,
            ..Default::default()
        };
        if !self.query_into(KMTQAITYPE_PHYSICALADAPTERPNPKEY, &mut request) {
            return None;
        }
        let path = wide_text(key.get(..len as usize)?);
        let mut parts = path.split('\\');
        parts.find(|p| p.eq_ignore_ascii_case("Enum"))?;
        let bus = parts.next()?;
        if !bus.eq_ignore_ascii_case("PCI") {
            return None;
        }
        let id = format!(r"{bus}\{}\{}", parts.next()?, parts.next()?);
        Node::locate(&id.encode_utf16().chain(Some(0)).collect::<Vec<_>>())
    }
    pub fn hybrid_integrated(&self) -> Option<bool> {
        let ty = self.query::<D3DKMT_ADAPTERTYPE>(KMTQAITYPE_ADAPTERTYPE)?;
        // d3dkmthk.h: a positive hybrid classification is usable on older DXCore
        // systems. Neither bit being set says nothing about a standalone iGPU.
        match unsafe { ty.Anonymous.Value } & 0x30 {
            0x20 => Some(true),
            0x10 => Some(false),
            _ => None,
        }
    }
    pub fn describe(&self, r: &mut Resource) {
        self.topology.sample(self, r);
        if let Some(node) = self.pci {
            r.diagnostics.pnp = node.id().map(|id| wide_text(&id));
            Pcie::read(node).describe(r);
        }
        if let Some(version) = self.query::<D3DKMT_DRIVERVERSION>(KMTQAITYPE_DRIVERVERSION) {
            let v = version.0;
            if (1000..10000).contains(&v) {
                r.add(
                    "Модель драйвера",
                    format!("WDDM {}.{}", v / 1000, (v / 100) % 10),
                );
            }
        }
        if let Some(address @ [bus, device, function]) = self.address() {
            r.diagnostics.pci = Some(address);
            r.add(
                "Расположение",
                format!("Шина PCI {bus}, устройство {device}, функция {function}"),
            );
        }
    }
}
fn display_only(flags: u32) -> bool {
    // D3DKMT_ADAPTERTYPE: IndirectDisplayDevice without RenderSupported or ComputeOnly.
    flags & (1 << 6) != 0 && flags & (1 | (1 << 11)) == 0
}
#[cfg(test)]
mod adapter_tests {
    use super::*;
    #[test]
    fn indirect_display_is_not_an_extra_gpu_with_duplicated_board_sensors() {
        assert!(display_only(0x342));
        for flags in [0x231b, 0x2323, 1 << 11, 0x342 | 1, 0] {
            assert!(!display_only(flags));
        }
    }
}
impl Drop for Kmt {
    fn drop(&mut self) {
        unsafe {
            let _ = D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER {
                hAdapter: self.handle,
            });
        }
    }
}

#[derive(Default)]
pub(super) struct Wifi {
    ssid: HashMap<u128, String>,
}
impl Wifi {
    pub fn read() -> Self {
        use windows::Networking::Connectivity::NetworkInformation;
        let mut info = Self::default();
        if let Ok(profiles) = NetworkInformation::GetConnectionProfiles() {
            for p in profiles {
                if p.IsWlanConnectionProfile() != Ok(true) {
                    continue;
                }
                if let (Ok(adapter), Ok(ssid)) = (
                    p.NetworkAdapter().and_then(|a| a.NetworkAdapterId()),
                    p.WlanConnectionProfileDetails()
                        .and_then(|d| d.GetConnectedSsid()),
                ) && !ssid.is_empty()
                {
                    info.ssid.insert(adapter.to_u128(), ssid.to_string());
                }
            }
        }
        info
    }
    pub fn describe(&self, id: &windows_sys::core::GUID, r: &mut Resource) {
        let guid = windows::core::GUID::from_values(id.data1, id.data2, id.data3, id.data4);
        if let Some(ssid) = self.ssid.get(&guid.to_u128()) {
            r.add("SSID", ssid);
        }
        unsafe {
            let mut handle = null_mut();
            let mut negotiated = 0;
            if WlanOpenHandle(2, null(), &mut negotiated, &mut handle) != 0 {
                return;
            }
            let mut size = 0;
            let mut data = null_mut();
            // Windows 11 SDK 26100. This opcode returns signal quality and PHY without requesting location.
            const REALTIME_CONNECTION_QUALITY: WLAN_INTF_OPCODE = 19;
            if WlanQueryInterface(
                handle,
                id,
                REALTIME_CONNECTION_QUALITY,
                null(),
                &mut size,
                &mut data,
                null_mut(),
            ) == 0
                && !data.is_null()
            {
                if size >= 24 {
                    let words = std::slice::from_raw_parts(data.cast::<u32>(), 6);
                    let standard = match words[0] {
                        2 | 5 => Some("802.11b"),
                        4 => Some("802.11a"),
                        6 => Some("802.11g"),
                        7 => Some("802.11n"),
                        8 => Some("802.11ac"),
                        9 => Some("802.11ad"),
                        10 => Some("802.11ax"),
                        11 => Some("802.11be"),
                        _ => None,
                    };
                    if let Some(standard) = standard {
                        r.add("Тип подключения", standard);
                    }
                    if words[1] <= 100 {
                        r.add("Уровень сигнала", format!("{} %", words[1]));
                    }
                }
                WlanFreeMemory(data);
            }
            WlanCloseHandle(handle, null());
        }
    }
}

#[derive(Default)]
pub(super) struct DiskRoles {
    pub system: Option<BTreeSet<u32>>,
}
impl DiskRoles {
    pub fn read() -> Self {
        let mut system = [0u16; 260];
        let windows = unsafe { GetWindowsDirectoryW(system.as_mut_ptr(), system.len() as u32) };
        let mut result = Self::default();
        if windows > 0 && (windows as usize) < system.len() {
            result.system = volume_disks(&wide_text(&system));
        }
        result
    }
}
pub(super) fn mounted_volume(path: &str) -> Option<(String, String)> {
    let name: Vec<_> = path.encode_utf16().chain(Some(0)).collect();
    let mut mount = [0u16; 1024];
    let mut volume = [0u16; 128];
    unsafe {
        if GetVolumePathNameW(name.as_ptr(), mount.as_mut_ptr(), mount.len() as u32) == 0
            || GetVolumeNameForVolumeMountPointW(
                mount.as_ptr(),
                volume.as_mut_ptr(),
                volume.len() as u32,
            ) == 0
        {
            return None;
        }
    }
    Some((wide_text(&mount), wide_text(&volume)))
}
pub(super) fn volume_disks(path: &str) -> Option<BTreeSet<u32>> {
    let path = path.strip_prefix(r"\??\").unwrap_or(path);
    let root = if path.starts_with(r"\Device\") {
        // EnumPageFiles can supply an NT device path. The first component after Device is its volume.
        let vol = path.strip_prefix(r"\Device\")?.split('\\').next()?;
        format!(r"\\?\GLOBALROOT\Device\{vol}")
    } else {
        mounted_volume(path)?.1.trim_end_matches('\\').into()
    };
    let root: Vec<_> = root.encode_utf16().chain(Some(0)).collect();
    unsafe {
        let h = CreateFileW(
            root.as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            null(),
            OPEN_EXISTING,
            0,
            null_mut(),
        );
        if h == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut buffer = [0u64; 1024];
        let mut used = 0;
        let ok = DeviceIoControl(
            h,
            IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS,
            null(),
            0,
            buffer.as_mut_ptr().cast(),
            size_of_val(&buffer) as u32,
            &mut used,
            null_mut(),
        );
        CloseHandle(h);
        let offset = std::mem::offset_of!(VOLUME_DISK_EXTENTS, Extents);
        if ok == 0 || (used as usize) < offset {
            return None;
        }
        let raw = buffer.as_ptr().cast::<VOLUME_DISK_EXTENTS>();
        let count = (*raw).NumberOfDiskExtents as usize;
        if count > (used as usize - offset) / size_of::<DISK_EXTENT>() {
            return None;
        }
        let extents = std::slice::from_raw_parts((*raw).Extents.as_ptr(), count);
        Some(extents.iter().map(|e| e.DiskNumber).collect())
    }
}
