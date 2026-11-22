use super::word;
use crate::performance::diagnostics::{AtaAttribute, DiskTemperature, DiskTemperatures};
use std::mem::offset_of;
use windows_sys::Win32::System::Ioctl::{
    STORAGE_TEMPERATURE_DATA_DESCRIPTOR as Descriptor, STORAGE_TEMPERATURE_INFO as Info,
};

pub(super) fn windows(data: &[u8], source: &'static str) -> Option<DiskTemperatures> {
    if word(data, offset_of!(Descriptor, Version))? as usize != size_of::<Descriptor>() {
        return None;
    }
    let data = data.get(..word(data, offset_of!(Descriptor, Size))? as usize)?;
    let count = u16::from_le_bytes(
        *data
            .get(offset_of!(Descriptor, InfoCount)..)?
            .first_chunk()?,
    );
    let records = data
        .get(offset_of!(Descriptor, TemperatureInfo)..)?
        .get(..usize::from(count) * size_of::<Info>())?;
    let mut values = DiskTemperatures::new();
    for row in records.as_chunks::<{ size_of::<Info>() }>().0 {
        let index = u16::from_le_bytes(*row[offset_of!(Info, Index)..].first_chunk()?);
        // Critical/WarningTemperature and Over/UnderThreshold aren't readings.
        let celsius = i16::from_le_bytes(*row[offset_of!(Info, Temperature)..].first_chunk()?);
        if (-100..=200).contains(&celsius) {
            values
                .entry(index)
                .or_insert(DiskTemperature { celsius, source });
        }
    }
    Some(values)
}

/// SMART 02h: composite in bytes 1–2; eight optional little-endian kelvin values in 200–215.
pub(super) fn nvme(log: &[u8; 512]) -> DiskTemperatures {
    let mut values = DiskTemperatures::new();
    for (index, at) in std::iter::once(1).chain((200..216).step_by(2)).enumerate() {
        let k = u16::from_le_bytes([log[at], log[at + 1]]);
        if (173..=473).contains(&k) {
            // The device resolves only whole kelvin. Round to whole °C, as Windows does.
            values.insert(
                index as u16,
                DiskTemperature {
                    celsius: k as i16 - 273,
                    source: "NVMe SMART · 02h",
                },
            );
        }
    }
    values
}

pub(super) fn ata(attrs: &[AtaAttribute], model: &str) -> DiskTemperatures {
    let raw = |id| {
        attrs
            .iter()
            .filter(|a| a.id == id)
            .map(|a| (a.raw & 0xff) as i16)
            .find(|t| (1..=125).contains(t))
    };
    // BE and C2 are vendor-defined and may be aliases. BE can even be an error
    // counter on SSDs. Use it alone only for families with that temperature encoding.
    let mut values = DiskTemperatures::new();
    if let Some((celsius, source)) = raw(0xc2).map(|t| (t, "ATA SMART · C2")).or_else(|| {
        raw(0xbe)
            .filter(|_| known_be_temperature(model))
            .map(|t| (t, "ATA SMART · BE"))
    }) {
        values.insert(0, DiskTemperature { celsius, source });
    }
    values
}

fn known_be_temperature(model: &str) -> bool {
    let model = model.to_ascii_uppercase();
    let mut words = model.split_ascii_whitespace();
    matches!(
        (words.next(), words.next(), words.next()),
        (
            Some("SAMSUNG"),
            Some("SSD"),
            Some("750" | "830" | "840" | "850" | "860" | "870")
        )
    ) || model.strip_prefix("ST").is_some_and(|m| {
        let family = m.trim_start_matches(|c: char| c.is_ascii_digit());
        family.len() < m.len() && ["DM", "NM", "VN"].iter().any(|s| family.starts_with(s))
    })
}
pub(super) fn fill_missing(values: &mut DiskTemperatures, fallback: &DiskTemperatures) {
    for (&index, &reading) in fallback {
        values.entry(index).or_insert(reading);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn descriptor(channels: &[(u16, i16)]) -> Vec<u8> {
        let start = offset_of!(Descriptor, TemperatureInfo);
        let len = start + size_of::<Info>() * channels.len();
        let mut b = vec![0; len];
        b[..4].copy_from_slice(&(size_of::<Descriptor>() as u32).to_le_bytes());
        b[4..8].copy_from_slice(&(len as u32).to_le_bytes());
        b[8..10].copy_from_slice(&85i16.to_le_bytes());
        b[10..12].copy_from_slice(&82i16.to_le_bytes());
        b[12..14].copy_from_slice(&(channels.len() as u16).to_le_bytes());
        for (row, (i, t)) in b[start..]
            .as_chunks_mut::<{ size_of::<Info>() }>()
            .0
            .iter_mut()
            .zip(channels)
        {
            row[..2].copy_from_slice(&i.to_le_bytes());
            row[2..4].copy_from_slice(&t.to_le_bytes());
            row[4..6].copy_from_slice(&78i16.to_le_bytes());
            row[6..8].copy_from_slice(&5i16.to_le_bytes());
        }
        b
    }
    fn pairs(map: DiskTemperatures) -> Vec<(u16, i16)> {
        map.into_iter().map(|(i, t)| (i, t.celsius)).collect()
    }
    #[test]
    fn windows_preserves_indices_equal_values_and_zero_but_never_promotes_limits() {
        let b = descriptor(&[(0, 46), (1, 46), (2, 50)]);
        assert_eq!(
            pairs(windows(&b, "disk").unwrap()),
            [(0, 46), (1, 46), (2, 50)]
        );
        let sparse = descriptor(&[
            (5, 0),
            (2, i16::MIN),
            (7, -9),
            (0, i16::MIN),
            (5, 0),
            (3, 350),
        ]);
        assert_eq!(pairs(windows(&sparse, "disk").unwrap()), [(5, 0), (7, -9)]);
        assert!(
            windows(&descriptor(&[(0, i16::MIN)]), "disk")
                .unwrap()
                .is_empty()
        );
        assert!(windows(&b[..b.len() - 1], "disk").is_none());
        let mut wrong = b.clone();
        wrong[12..14].copy_from_slice(&u16::MAX.to_le_bytes());
        assert!(windows(&wrong, "disk").is_none());
        let mut wrong = b.clone();
        wrong[4..8].copy_from_slice(&24u32.to_le_bytes());
        assert!(windows(&wrong, "disk").is_none());
        let mut wrong = b;
        wrong[..4].fill(0);
        assert!(windows(&wrong, "disk").is_none());
    }
    #[test]
    fn nvme_keeps_sparse_slots_including_the_eighth_and_ignores_time_over_threshold() {
        let mut b = [0; 512];
        b[1..3].copy_from_slice(&319u16.to_le_bytes());
        b[192..200].fill(77);
        for (i, k) in [(0, 319u16), (1, 323), (2, u16::MAX), (6, 273), (7, 300)] {
            b[200 + 2 * i..202 + 2 * i].copy_from_slice(&k.to_le_bytes());
        }
        assert_eq!(
            pairs(nvme(&b)),
            [(0, 46), (1, 46), (2, 50), (7, 0), (8, 27)]
        );
        b[1..3].fill(0);
        assert!(!nvme(&b).contains_key(&0));
        b[200..216].fill(0);
        assert!(nvme(&b).is_empty());
    }
    #[test]
    fn ata_returns_one_current_byte_only_from_a_valid_sector() {
        fn sector(be: u8, c2: u8) -> [u8; 516] {
            let mut b = [0u8; 516];
            b[4] = 1;
            b[6..17].copy_from_slice(&[0xbe, 0, 0, 95, 92, be, 0, 22, 65, 0, 0]);
            b[18..29].copy_from_slice(&[0xc2, 0, 0, 93, 91, c2, 0, 20, 70, 0, 0]);
            b[515] = 0u8.wrapping_sub(b[4..515].iter().copied().fold(0u8, u8::wrapping_add));
            b
        }
        let smart = super::super::smart::ata;
        let r = smart(&sector(38, 46), "HGST HUS728T8TAL5200").unwrap();
        assert_eq!(pairs(r.temperatures), [(0, 46)]);
        assert_eq!(r.attributes[0].worst, 92);
        let mut b = sector(38, 255);
        assert_eq!(
            pairs(smart(&b, "Samsung SSD 850 EVO 500GB").unwrap().temperatures),
            [(0, 38)]
        );
        assert!(smart(&b, "XF1230-1A0480").unwrap().temperatures.is_empty()); // BE = SATA errors
        b[20] ^= 1;
        assert!(smart(&b, "Samsung SSD 850 EVO 500GB").is_none());
    }
}
