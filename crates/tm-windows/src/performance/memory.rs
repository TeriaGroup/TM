//! SMBIOS Type 17 describes a memory device as configured by firmware. It is not an SPD dump.
use std::collections::{HashMap, hash_map::Entry};
pub mod cpuz;
pub mod spd;

pub const PRIMARY_TIMINGS: &[&str] = &["CL", "tRCDRD", "tRCDWR", "tRP", "tRAS", "tRC"];
pub const SECONDARY_TIMINGS: &[&str] = &[
    "tCWL", "tRRDS", "tRRDL", "tFAW", "tWTRS", "tWTRL", "tWR", "tRTP", "tRFC", "tRFC2", "tRFC4",
    "tRFCsb", "tREFI",
];
pub const SMU_SOURCE: &str = "TM · AMD SMU";
pub const UMC_SOURCE: &str = "TM · AMD UMC";
pub const PMIC_SOURCE: &str = "TM · DDR5 PMIC5100 ADC";

#[derive(Clone, Debug, Default)]
pub struct Dimm {
    pub handle: u16,
    /// Only Type 17 Size == 0 means the socket is empty. Unknown capacity does not.
    pub empty: bool,
    pub locator: String,
    pub bank: String,
    pub maker: String,
    pub part: String,
    pub serial: String,
    pub capacity: Option<u64>,
    pub kind: Option<&'static str>,
    pub form: Option<&'static str>,
    pub data_bits: Option<u16>,
    pub total_bits: Option<u16>,
    pub ranks: Option<u8>,
    pub rated: Option<u32>,
    pub configured: Option<u32>,
    pub voltage: [Option<u16>; 3],
}
impl Dimm {
    pub fn slot(&self) -> String {
        match (self.bank.is_empty(), self.locator.is_empty()) {
            (false, false) if self.bank != self.locator => {
                format!("{} · {}", self.bank, self.locator)
            }
            (_, false) => self.locator.clone(),
            (false, true) => self.bank.clone(),
            _ => format!("DIMM {:04X}", self.handle),
        }
    }
}
fn half(b: &[u8], n: usize) -> Option<u16> {
    Some(u16::from_le_bytes(*b.get(n..)?.first_chunk()?))
}
fn word(b: &[u8], n: usize) -> Option<u32> {
    Some(u32::from_le_bytes(*b.get(n..)?.first_chunk()?))
}
fn text(bytes: &[u8]) -> String {
    let s = String::from_utf8_lossy(bytes).trim().to_owned();
    if [
        "unknown",
        "not specified",
        "not available",
        "default string",
        "to be filled by o.e.m.",
        "none",
    ]
    .iter()
    .any(|n| s.eq_ignore_ascii_case(n))
    {
        String::new()
    } else {
        s
    }
}
pub(super) struct Inventory {
    pub slots: Vec<Dimm>,
    pub undescribed: usize,
}
pub(super) fn inventory(mut b: &[u8]) -> Inventory {
    let mut modules = Vec::new();
    let mut parents = HashMap::new();
    let mut arrays = HashMap::new();
    while let Some(header) = b.first_chunk::<4>() {
        let len = header[1] as usize;
        if header[0] == 127 || !(4..=b.len()).contains(&len) {
            break;
        }
        let Some(end) = b[len..].windows(2).position(|w| w == [0, 0]) else {
            break;
        };
        let (r, strings) = (&b[..len], &b[len..len + end]);
        b = &b[len + end + 2..];
        let handle = u16::from_le_bytes([header[2], header[3]]);
        if header[0] == 16
            && let Some(count) = half(r, 13)
        {
            let declaration = Some((r[5], count));
            arrays
                .entry(handle)
                .and_modify(|v| {
                    if *v != declaration {
                        *v = None;
                    }
                })
                .or_insert(declaration);
        }
        if header[0] != 17 || len < 0x15 {
            continue;
        }
        let Entry::Vacant(parent) = parents.entry(handle) else {
            continue;
        };
        parent.insert(half(r, 4).unwrap());
        let size = half(r, 12).unwrap();
        let string = |at: usize| {
            r.get(at)
                .and_then(|i| i.checked_sub(1))
                .and_then(|i| strings.split(|c| *c == 0).nth(i as usize))
                .map(text)
                .unwrap_or_default()
        };
        let slot = Dimm {
            handle,
            empty: size == 0,
            locator: string(16),
            bank: string(17),
            ..Default::default()
        };
        if slot.empty {
            // Some firmware repeats part/serial/speed from the previous populated socket.
            modules.push(slot);
            continue;
        }
        let positive = |at| half(r, at).filter(|v| !matches!(v, 0 | 0xffff));
        let speed = |at, ext| match half(r, at)? {
            0 => None,
            0xffff => word(r, ext).filter(|v| *v > 0 && *v != u32::MAX),
            v => Some(v.into()),
        };
        let serial = string(24);
        modules.push(Dimm {
            maker: string(23),
            part: string(26),
            serial: if serial.chars().all(|c| c == '0') || serial.eq_ignore_ascii_case("ffffffff") {
                String::new()
            } else {
                serial
            },
            capacity: match size {
                0xffff | 0x8000 => None,
                0x7fff => word(r, 28)
                    .filter(|v| (1..=0x7fff_ffff).contains(v))
                    .map(|v| u64::from(v) << 20),
                v if v & 0x8000 != 0 => Some(u64::from(v & 0x7fff) << 10),
                v => Some(u64::from(v) << 20),
            },
            kind: match r[18] {
                0x12 => Some("DDR"),
                0x13 => Some("DDR2"),
                0x18 => Some("DDR3"),
                0x1a => Some("DDR4"),
                0x22 => Some("DDR5"),
                0x1b => Some("LPDDR"),
                0x1c => Some("LPDDR2"),
                0x1d => Some("LPDDR3"),
                0x1e => Some("LPDDR4"),
                0x23 => Some("LPDDR5"),
                _ => None,
            },
            form: match r[14] {
                9 => Some("DIMM"),
                13 => Some("SO-DIMM"),
                16 => Some("Die"),
                _ => None,
            },
            total_bits: positive(8),
            data_bits: positive(10),
            ranks: r.get(27).map(|v| v & 15).filter(|n| *n > 0),
            rated: speed(21, 84),
            configured: speed(32, 88),
            voltage: [positive(34), positive(36), positive(38)],
            ..slot
        });
    }
    let mut described = HashMap::new();
    modules.retain(|d| {
        let array = parents[&d.handle];
        *described.entry(array).or_insert(0usize) += 1;
        // Type 16 Use: video, flash, nonvolatile and cache arrays are not system DIMMs.
        !matches!(arrays.get(&array), Some(Some((4..=7, _))))
    });
    let undescribed = arrays
        .into_iter()
        .filter_map(|(id, entry)| {
            let (3, count @ 1..=0xfffe) = entry? else {
                return None;
            };
            Some(usize::from(count).saturating_sub(described.get(&id).copied().unwrap_or(0)))
        })
        .sum();
    modules.sort_by(|a, b| (&a.bank, &a.locator, a.handle).cmp(&(&b.bank, &b.locator, b.handle)));
    Inventory {
        slots: modules,
        undescribed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn distinguish_empty_unknown_and_extended_dimm_with_two_speeds() {
        let mut b = vec![];
        for (id, n) in [(5u16, 0x7fffu16), (6, 0xffff), (7, 0)] {
            let mut r = [0u8; 92];
            r[0] = 17;
            r[1] = 92;
            r[2..4].copy_from_slice(&id.to_le_bytes());
            r[12..14].copy_from_slice(&n.to_le_bytes());
            r[16] = 1;
            r[17] = 2;
            r[23] = 3;
            r[26] = 4;
            r[18] = 0x22;
            r[28..32].copy_from_slice(&32768u32.to_le_bytes());
            r[21..23].copy_from_slice(&4800u16.to_le_bytes());
            r[32..34].fill(255);
            r[88..92].copy_from_slice(&6000u32.to_le_bytes());
            b.extend(r);
            b.extend(b"DIMM 1\0BANK A\0Kingston\0Example\0\0");
        }
        b.extend_from_within(..); // Broken firmware repeating a handle is not another slot.
        let m = inventory(&b).slots;
        assert_eq!(m.len(), 3);
        assert_eq!(m[0].capacity, Some(32 << 30));
        assert_eq!((m[0].rated, m[0].configured), (Some(4800), Some(6000)));
        assert_eq!(m[1].capacity, None);
        assert!(!m[1].empty);
        assert!(m[2].empty && m[2].part.is_empty() && m[2].configured.is_none());
        assert_eq!(m[2].slot(), "BANK A · DIMM 1");
        assert_eq!(m[0].part, "Example");
        assert!(inventory(&b[..80]).slots.is_empty());
    }
    #[test]
    fn incomplete_system_arrays_do_not_turn_undescribed_or_video_devices_into_empty_ram() {
        fn array(id: u8, kind: u8, n: u8) -> Vec<u8> {
            let mut b = vec![0; 17];
            b[..4].copy_from_slice(&[16, 15, id, 0]);
            b[5] = kind;
            b[13] = n;
            b
        }
        fn slot(id: u8, parent: u8, mb: u8) -> Vec<u8> {
            let mut b = vec![0; 23];
            b[..5].copy_from_slice(&[17, 21, id, 0, parent]);
            b[12] = mb;
            b
        }
        let b = [
            slot(8, 1, 64),
            slot(9, 1, 0),
            slot(10, 2, 0),
            array(2, 4, 16),
            array(1, 3, 4),
        ]
        .concat();
        let inv = inventory(&b);
        assert_eq!((inv.slots.len(), inv.undescribed), (2, 2));
        assert_eq!(inv.slots.iter().filter(|s| s.empty).count(), 1);
        let inv = inventory(&array(3, 3, 4));
        assert!(inv.slots.is_empty());
        assert_eq!(inv.undescribed, 4);
    }
}
