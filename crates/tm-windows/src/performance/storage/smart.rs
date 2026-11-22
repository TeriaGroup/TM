use super::{Device, word};
use crate::performance::diagnostics::{AtaAttribute, Smart};
use std::{
    mem::{offset_of, size_of},
    time::Instant,
};
use windows_sys::Win32::System::Ioctl::*;

pub(super) fn nvme(dev: &Device, native: bool) -> Option<Smart> {
    type Data = STORAGE_PROTOCOL_SPECIFIC_DATA;
    let base = offset_of!(STORAGE_PROPERTY_QUERY, AdditionalParameters);
    for property in [
        StorageDeviceProtocolSpecificProperty,
        StorageAdapterProtocolSpecificProperty,
    ] {
        // Only a known NVMe controller can supply the adapter-wide health log for this disk.
        if !native && property == StorageAdapterProtocolSpecificProperty {
            continue;
        }
        let mut buf = [0u8; size_of::<STORAGE_PROTOCOL_DATA_DESCRIPTOR>() + 512];
        let mut set = |at: usize, v: u32| buf[at..at + 4].copy_from_slice(&v.to_le_bytes());
        set(0, property as u32);
        set(
            base + offset_of!(Data, ProtocolType),
            ProtocolTypeNvme as u32,
        );
        set(
            base + offset_of!(Data, DataType),
            NVMeDataTypeLogPage as u32,
        );
        set(base + offset_of!(Data, ProtocolDataRequestValue), 2); // SMART / Health Information log page
        set(
            base + offset_of!(Data, ProtocolDataOffset),
            size_of::<Data>() as u32,
        );
        set(base + offset_of!(Data, ProtocolDataLength), 512);
        let n = buf.len();
        if let Some(report) = dev
            .query(IOCTL_STORAGE_QUERY_PROPERTY, n, &mut buf)
            .and_then(nvme_descriptor)
        {
            return Some(report);
        }
    }
    None
}
fn nvme_descriptor(b: &[u8]) -> Option<Smart> {
    type D = STORAGE_PROTOCOL_DATA_DESCRIPTOR;
    type P = STORAGE_PROTOCOL_SPECIFIC_DATA;
    let head = size_of::<D>();
    let base = offset_of!(D, ProtocolSpecificData);
    if word(b, 0)? as usize != head || word(b, 4)? as usize != head {
        return None;
    }
    let p = b.get(base..)?;
    if word(p, offset_of!(P, ProtocolType))? != ProtocolTypeNvme as u32
        || word(p, offset_of!(P, DataType))? != NVMeDataTypeLogPage as u32
    {
        return None;
    }
    let off = word(p, offset_of!(P, ProtocolDataOffset))? as usize;
    let n = word(p, offset_of!(P, ProtocolDataLength))? as usize;
    if off < size_of::<P>() || n < 512 {
        return None;
    }
    nvme_log(p.get(off..off.checked_add(n)?)?.first_chunk()?)
}
fn nvme_log(b: &[u8; 512]) -> Option<Smart> {
    if b.iter().all(|v| *v == 0) || b.iter().all(|v| *v == 255) {
        return None;
    }
    let mut values = Vec::new();
    let mut add = |k: &str, v: String| values.push((k.to_owned(), v));
    add("Критические предупреждения", format!("0x{:02X}", b[0]));
    for (i, label) in [
        "Резерв ниже порога",
        "Температура за пределами допустимой",
        "Надёжность носителя снижена",
        "Только чтение",
        "Отказ резервного питания",
        "Проблема резервной памяти",
    ]
    .iter()
    .enumerate()
    {
        if b[0] & (1 << i) != 0 {
            add(label, "Да".into());
        }
    }
    for (i, label) in [
        (3, "Доступный резерв"),
        (4, "Порог резерва"),
        (5, "Ресурс использован"),
    ] {
        if i == 5 && b[i] == 255 {
            add(label, "≥ 255 %".into())
        } else if i == 5 || b[i] <= 100 {
            add(label, format!("{} %", b[i]));
        }
    }
    for (at, label) in [
        (32, "Прочитано"),
        (48, "Записано"),
        (64, "Команды чтения"),
        (80, "Команды записи"),
        (96, "Контроллер занят, мин"),
        (112, "Включения"),
        (128, "Наработка, ч"),
        (144, "Нештатные выключения"),
        (160, "Ошибки носителя"),
        (176, "Записи журнала ошибок"),
    ] {
        let n = u128::from_le_bytes(*b[at..].first_chunk()?);
        let v = if at <= 48 && n == 0 {
            "Не сообщается".into()
        } else if at <= 48 {
            format!("{:.3} ТБ ({} × 512 000 Б)", n as f64 * 512_000. / 1e12, n).replace('.', ",")
        } else {
            n.to_string()
        };
        add(label, v);
    }
    Some(Smart {
        source: "NVMe · SMART / Health Information (02h)",
        sampled: Instant::now(),
        warning: Some(b[0] != 0),
        temperatures: super::temperature::nvme(b),
        values,
        attributes: vec![],
    })
}
/// Some SCSI devices and bridges only implement the Windows failure-prediction status.
/// Their vendor payload must not be interpreted as an ATA attributes table.
pub(super) fn prediction(b: &[u8]) -> Option<Smart> {
    b.get(..516)?;
    let warning = word(b, 0)? != 0;
    Some(Smart {
        source: "Windows Storage · прогноз отказа",
        sampled: Instant::now(),
        warning: Some(warning),
        temperatures: Default::default(),
        values: vec![
            (
                "Прогноз отказа".into(),
                if warning {
                    "Устройство сообщает о риске"
                } else {
                    "Не установлен"
                }
                .into(),
            ),
            ("Таблица атрибутов".into(), "Не предоставлена".into()),
        ],
        attributes: vec![],
    })
}
pub(super) fn ata(b: &[u8], model: &str) -> Option<Smart> {
    let predict = word(b, 0)?;
    let sector = b.get(4..516)?;
    let revision = u16::from_le_bytes([sector[0], sector[1]]);
    if matches!(revision, 0 | 0xffff) || sector.iter().fold(0u8, |s, &v| s.wrapping_add(v)) != 0 {
        return None;
    }
    let mut attrs = Vec::new();
    for a in sector[2..362]
        .as_chunks::<12>()
        .0
        .iter()
        .filter(|a| !matches!(a[0], 0 | 255))
    {
        let mut raw = [0u8; 8];
        raw[..6].copy_from_slice(&a[5..11]);
        attrs.push(AtaAttribute {
            id: a[0],
            current: a[3],
            worst: a[4],
            raw: u64::from_le_bytes(raw),
        });
    }
    if attrs.is_empty() {
        return None;
    }
    Some(Smart {
        source: "ATA SMART · Windows Storage",
        sampled: Instant::now(),
        warning: Some(predict != 0),
        temperatures: super::temperature::ata(&attrs, model),
        values: vec![(
            "Прогноз отказа".into(),
            if predict != 0 {
                "Устройство сообщает о риске"
            } else {
                "Не установлен"
            }
            .into(),
        )],
        attributes: attrs,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn descriptor_checks_both_lengths_and_offset_before_using_log() {
        type D = STORAGE_PROTOCOL_DATA_DESCRIPTOR;
        type P = STORAGE_PROTOCOL_SPECIFIC_DATA;
        let head = size_of::<D>();
        let base = offset_of!(D, ProtocolSpecificData);
        let mut b = vec![0u8; head + 512];
        let put = |b: &mut [u8], i: usize, x: u32| b[i..i + 4].copy_from_slice(&x.to_le_bytes());
        for (i, x) in [
            (0, head as u32),
            (4, head as u32),
            (base + offset_of!(P, ProtocolType), ProtocolTypeNvme as u32),
            (base + offset_of!(P, DataType), NVMeDataTypeLogPage as u32),
            (
                base + offset_of!(P, ProtocolDataOffset),
                size_of::<P>() as u32,
            ),
            (base + offset_of!(P, ProtocolDataLength), 512),
        ] {
            put(&mut b, i, x);
        }
        b[head + 3] = 99;
        b[head + 32] = 2;
        let v = nvme_descriptor(&b).unwrap().values;
        assert!(
            v.iter()
                .any(|(k, v)| k == "Прочитано" && v.contains("2 × 512 000"))
        );
        assert!(
            v.iter()
                .any(|(k, v)| k == "Записано" && v == "Не сообщается")
        );
        assert!(nvme_descriptor(&b[..b.len() - 1]).is_none());
        for (i, x) in [
            (4, 0),
            (base, 0),
            (base + offset_of!(P, ProtocolDataOffset), u32::MAX),
            (base + offset_of!(P, ProtocolDataOffset), 0),
            (base + offset_of!(P, ProtocolDataLength), 16),
        ] {
            let mut wrong = b.clone();
            put(&mut wrong, i, x);
            assert!(nvme_descriptor(&wrong).is_none());
        }
    }
    #[test]
    fn health_preserves_zero_counter_and_128_bit_totals() {
        let mut log = [0u8; 512];
        log[0] = 4;
        log[5] = 112;
        log[128..144].copy_from_slice(&(1u128 << 74).to_le_bytes());
        let s = nvme_log(&log).unwrap();
        assert_eq!(s.warning, Some(true));
        assert!(
            s.values
                .contains(&("Наработка, ч".into(), (1u128 << 74).to_string()))
        );
        assert!(s.values.contains(&("Ошибки носителя".into(), "0".into())));
        assert!(nvme_descriptor(&log).is_none());
    }
    #[test]
    fn ata_attributes_require_a_real_sector_and_keep_vendor_raw() {
        let mut b = [0u8; 516];
        b[4] = 1;
        b[6..13].copy_from_slice(&[5, 3, 0, 97, 96, 7, 1]);
        b[515] = 0u8.wrapping_sub(b[4..515].iter().copied().fold(0u8, u8::wrapping_add));
        let s = ata(&b, "").unwrap();
        assert_eq!((s.attributes[0].current, s.attributes[0].raw), (97, 263));
        b[30] = 1;
        assert!(ata(&b, "").is_none());
    }
}
