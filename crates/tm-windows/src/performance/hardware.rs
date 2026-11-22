use super::wide_text;
use std::ptr::null_mut;
use windows_sys::Win32::System::{Registry::*, SystemInformation::*};

#[derive(Default)]
pub(super) struct Hardware {
    pub modules: std::sync::Arc<[super::memory::Dimm]>,
    pub cpu: String,
    pub rated_mhz: Option<u32>,
    pub cores: usize,
    pub sockets: usize,
    pub caches: [u64; 3],
    pub memory_slots: usize,
    pub undescribed_slots: usize,
    pub occupied: usize,
    pub ram_speed: Option<u32>,
    pub ram_type: Option<&'static str>,
    pub ram_form: Option<&'static str>,
    pub installed_ram: Option<u64>,
}

impl Hardware {
    pub fn read() -> Self {
        let mut result = Self::default();
        let subkey: Vec<_> = r"HARDWARE\DESCRIPTION\System\CentralProcessor\0"
            .encode_utf16()
            .chain(Some(0))
            .collect();
        let reg = |key: &str, flag, buf: &mut [u8]| unsafe {
            let key: Vec<_> = key.encode_utf16().chain(Some(0)).collect();
            let mut bytes = buf.len() as u32;
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                subkey.as_ptr(),
                key.as_ptr(),
                flag,
                null_mut(),
                buf.as_mut_ptr().cast(),
                &mut bytes,
            ) == 0
        };
        let mut name = [0u8; 512];
        if reg("ProcessorNameString", RRF_RT_REG_SZ, &mut name) {
            let utf16: Vec<_> = name
                .as_chunks::<2>()
                .0
                .iter()
                .copied()
                .map(u16::from_le_bytes)
                .collect();
            result.cpu = wide_text(&utf16).trim().into();
        }
        let mut mhz = [0u8; 4];
        if reg("~MHz", RRF_RT_REG_DWORD, &mut mhz) {
            result.rated_mhz = Some(u32::from_le_bytes(mhz)).filter(|v| *v != 0);
        }
        unsafe {
            let mut bytes = 0;
            GetLogicalProcessorInformationEx(RelationAll, null_mut(), &mut bytes);
            let mut buf = vec![0u64; (bytes as usize).div_ceil(8)];
            if !buf.is_empty()
                && GetLogicalProcessorInformationEx(
                    RelationAll,
                    buf.as_mut_ptr().cast(),
                    &mut bytes,
                ) != 0
            {
                let bytes = std::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), bytes as usize);
                let mut entries = bytes;
                while entries.len() >= 8 {
                    let relation = i32::from_le_bytes(entries[0..4].try_into().unwrap());
                    let len = u32::from_le_bytes(entries[4..8].try_into().unwrap()) as usize;
                    if !(8..=entries.len()).contains(&len) {
                        break;
                    }
                    #[allow(non_upper_case_globals)]
                    // Windows SDK names for processor relationships.
                    match relation {
                        RelationProcessorCore => result.cores += 1,
                        RelationProcessorPackage => result.sockets += 1,
                        RelationCache if len >= 16 => {
                            let level = entries[8] as usize;
                            let bytes = u32::from_le_bytes(entries[12..16].try_into().unwrap());
                            if (1..=3).contains(&level) {
                                result.caches[level - 1] += u64::from(bytes);
                            }
                        }
                        _ => {}
                    }
                    entries = &entries[len..];
                }
            }
            let mut kb = 0;
            if GetPhysicallyInstalledSystemMemory(&mut kb) != 0 {
                result.installed_ram = kb.checked_mul(1024);
            }
            let len = GetSystemFirmwareTable(RSMB, 0, null_mut(), 0);
            if len > 8 && len < 16_777_216 {
                let mut buf = vec![0; len as usize];
                let read = GetSystemFirmwareTable(RSMB, 0, buf.as_mut_ptr(), len);
                if read > 8 && read <= len {
                    let n = u32::from_le_bytes(buf[4..8].try_into().unwrap()) as usize;
                    if let Some(records) = buf[8..read as usize].get(..n) {
                        result.read_smbios(records);
                    }
                }
            }
        }
        result
    }

    fn read_smbios(&mut self, records: &[u8]) {
        let inventory = super::memory::inventory(records);
        let modules = inventory.slots;
        self.undescribed_slots = inventory.undescribed;
        self.memory_slots = modules.len();
        let installed = || modules.iter().filter(|m| !m.empty);
        self.occupied = installed().count();
        if let Some(first) = installed().next() {
            self.ram_speed = first
                .configured
                .filter(|v| installed().all(|m| m.configured == Some(*v)));
            self.ram_type = first
                .kind
                .filter(|v| installed().all(|m| m.kind == Some(*v)));
            self.ram_form = first
                .form
                .filter(|v| installed().all(|m| m.form == Some(*v)));
        }
        self.modules = modules.into();
    }
}
