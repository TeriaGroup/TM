use super::super::{
    Unit,
    diagnostics::{Fact, fact},
};
use windows::Win32::Graphics::DXCore::*;

pub(super) fn ids(out: &mut Vec<Fact>, [vendor, device, sub, rev]: [u32; 4], source: &'static str) {
    if matches!(vendor, 0 | 0xffff | u32::MAX) || matches!(device, 0 | u32::MAX) {
        return;
    }
    let bus = if vendor <= 0xffff { "PCI" } else { "ACPI" };
    fact(
        out,
        "Адаптер",
        format!("ID {bus} (VEN:DEV)"),
        format!("{vendor:04X}:{device:04X}"),
        source,
    );
    if sub != 0 && sub != u32::MAX {
        fact(
            out,
            "Адаптер",
            "ID подсистемы",
            format!("{sub:08X}"),
            source,
        );
        if bus == "PCI" && !matches!(sub & 0xffff, 0 | 0xffff) {
            let id = sub & 0xffff;
            // PCI subsystem vendor is the low word of Windows' SUBSYS_ssssvvvv.
            let name = match id {
                0x1002 => "AMD",
                0x10de => "NVIDIA",
                0x8086 => "Intel",
                0x1043 => "ASUS",
                0x1458 => "Gigabyte",
                0x1462 => "MSI",
                0x1565 => "Biostar",
                0x1849 => "ASRock",
                0x19da => "Zotac",
                0x3842 => "EVGA",
                0x1028 => "Dell",
                0x103c => "HP",
                0x17aa => "Lenovo",
                _ => "",
            };
            let value = if name.is_empty() {
                format!("PCI ID {id:04X}")
            } else {
                format!("{name} ({id:04X})")
            };
            fact(
                out,
                "Адаптер",
                "Производитель платы",
                value,
                "PCI · Subvendor",
            );
        }
    }
    if rev != u32::MAX {
        fact(out, "Адаптер", "Ревизия", format!("{rev:02X}"), source);
    }
    if matches!(vendor, 0x1002 | 0x8086) {
        for label in ["NVIDIA SLI", "CUDA", "PhysX (GPU)"] {
            fact(
                out,
                "Технологии",
                label,
                "Не применяется",
                "Технология NVIDIA",
            );
        }
    }
}

pub(super) struct RenderSpec {
    boost_khz: u32,
    rops: u32,
    tmus: u32,
}
pub(super) fn reference(out: &mut Vec<Fact>, vendor: u32, device: u32) -> Option<RenderSpec> {
    if (vendor, device) == (0x1002, 0x13c0)
        && out
            .iter()
            .any(|f| f.label == "Ядра GPU" && f.value == "128")
    {
        // pci.ids: Granite Ridge; TechPowerUp Radeon Graphics 128SP, c3993.
        for (group, label, value) in [
            (
                "Кристалл",
                "Графический процессор",
                "Granite Ridge · RDNA 2",
            ),
            ("Кристалл", "ROPs", "4"),
            ("Кристалл", "TMUs", "8"),
            ("Штатные частоты", "Default Clock", "400 МГц"),
            ("Штатные частоты", "Boost Clock", "2200 МГц"),
            ("Технологии", "OpenGL по паспорту", "4.6"),
        ] {
            fact(
                out,
                group,
                label,
                value,
                "TechPowerUp · паспорт Radeon Graphics 128SP",
            );
        }
        return Some(RenderSpec {
            boost_khz: 2_200_000,
            rops: 4,
            tmus: 8,
        });
    }
    if vendor != 0x10de || device != 0x2c02 {
        return None;
    }
    // NVIDIA RTX Blackwell GPU Architecture, Appendix B, GeForce RTX 5080 Specifications.
    let src = "NVIDIA · паспорт RTX 5080";
    for (group, label, value) in [
        ("Кристалл", "Графический процессор", "GB203 · Blackwell"),
        ("Кристалл", "Техпроцесс", "TSMC 4N"),
        ("Адаптер", "Дата выхода модели", "30.01.2025"),
        ("Кристалл", "Площадь кристалла", "378 мм²"),
        ("Кристалл", "Транзисторы", "45,6 млрд"),
        ("Кристалл", "ROPs", "112"),
        ("Кристалл", "TMUs", "336"),
        ("Память", "Тип видеопамяти", "GDDR7"),
        ("Память", "Номинальный объём", "16 ГиБ"),
        ("Технологии", "OpenGL по паспорту", "4.6"),
        ("Память", "Скорость передачи на вывод", "30 Гбит/с"),
        (
            "Пропускная способность по паспорту",
            "Пропускная способность VRAM",
            "960 ГБ/с",
        ),
        ("Технологии", "NVIDIA SLI", "Не поддерживается"),
        (
            "Технологии",
            "PhysX (GPU)",
            "Поддерживается · совместимость зависит от версии PhysX и драйвера",
        ),
    ] {
        fact(out, group, label, value, src);
    }
    Some(RenderSpec {
        boost_khz: 2_617_000,
        rops: 112,
        tmus: 336,
    })
}
#[derive(Default)]
pub(in crate::performance) struct Raster {
    pub boost_khz: Option<u32>,
    pub rops: Option<u32>,
}
impl Raster {
    pub(super) fn fillrates(&self, out: &mut Vec<Fact>, spec: Option<RenderSpec>) {
        let Some(khz) = self
            .boost_khz
            .or_else(|| spec.as_ref().map(|s| s.boost_khz))
        else {
            return;
        };
        for (label, count, unit) in [
            (
                "Pixel Fillrate",
                self.rops.or_else(|| spec.as_ref().map(|s| s.rops)),
                "Гпикс/с",
            ),
            ("Texture Fillrate", spec.as_ref().map(|s| s.tmus), "Гтекс/с"),
        ] {
            let Some(count) = count else { continue };
            let rate = format!("{:.1}", f64::from(count) * f64::from(khz) / 1e6).replace('.', ",");
            let source = if self.boost_khz.is_none() {
                "Расчёт · эталонный Boost модели"
            } else if label == "Pixel Fillrate" && self.rops.is_some() {
                "Расчёт · активные ROPs × Boost платы"
            } else {
                "Расчёт · паспортные блоки × Boost платы"
            };
            fact(
                out,
                "Пропускная способность по паспорту",
                label,
                format!("{rate} {unit}"),
                source,
            );
        }
    }
}
pub(super) fn memory(out: &mut Vec<Fact>, sizes: [Option<u64>; 3], source: &'static str) {
    for (label, size) in [
        "Выделенная видеопамять",
        "Зарезервированная системная память",
        "Лимит общей памяти",
    ]
    .into_iter()
    .zip(sizes)
    {
        if let Some(n) = size {
            fact(
                out,
                "Память",
                label,
                Unit::Bytes.format(Some(n as f64)),
                source,
            );
        }
    }
}
pub(super) fn board(out: &mut Vec<Fact>, ids: [u32; 3]) {
    if ids != [0x10de, 0x2c02, 0x53101462]
        || !out
            .iter()
            .any(|f| f.label == "Версия VBIOS" && f.value.eq_ignore_ascii_case("98.03.6C.00.24"))
    {
        return;
    }
    // TPU VGA BIOS #281166 (user-submitted). Same version/IDs is not a byte-for-byte ROM match.
    let source = "TechPowerUp · справочный ROM #281166";
    fact(
        out,
        "Адаптер",
        "UEFI (VBIOS)",
        "Есть в образе с этой версией и PCI ID; локальный ROM не считан",
        source,
    );
    for (label, value) in [
        ("Default Clock", "2295 МГц"),
        ("Boost Clock", "2640 МГц"),
        ("Memory Clock", "1875 МГц"),
    ] {
        if !out.iter().any(|f| f.label == label) {
            fact(out, "Штатные частоты", label, value, source);
        }
    }
}
pub(super) fn apis(out: &mut Vec<Fact>, a: &IDXCoreAdapter) {
    let supported = [
        (
            "Direct3D 11 Graphics",
            DXCORE_ADAPTER_ATTRIBUTE_D3D11_GRAPHICS,
        ),
        (
            "Direct3D 12 Graphics",
            DXCORE_ADAPTER_ATTRIBUTE_D3D12_GRAPHICS,
        ),
        (
            "Direct3D 12 Core Compute",
            DXCORE_ADAPTER_ATTRIBUTE_D3D12_CORE_COMPUTE,
        ),
    ]
    .into_iter()
    .filter_map(|(name, guid)| unsafe { a.IsAttributeSupported(&guid) }.then_some(name))
    .collect::<Vec<_>>();
    fact(
        out,
        "Интерфейсы",
        "Заявленные API",
        supported.join(", "),
        "DXCore",
    );
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn granite_ridge_reference_requires_its_pci_id_and_128_reported_shaders() {
        let mut rows = vec![];
        assert!(reference(&mut rows, 0x1002, 0x13c0).is_none());
        fact(&mut rows, "Адаптер", "Ядра GPU", 128, "AMD ADL");
        assert!(reference(&mut rows, 0x1002, 0x164e).is_none());
        let spec = reference(&mut rows, 0x1002, 0x13c0);
        assert_eq!(spec.unwrap().tmus, 8);
        assert!(!rows.iter().any(|f| f.label == "Транзисторы"));
    }
    #[test]
    fn fillrates_use_the_boards_boost_and_never_lend_its_sku_to_another_gpu() {
        let mut out = vec![];
        let board = Raster {
            boost_khz: Some(2_640_000),
            rops: Some(104),
        };
        board.fillrates(&mut out, None);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].value, "274,6 Гпикс/с");
        out.clear();
        board.fillrates(
            &mut out,
            Some(RenderSpec {
                boost_khz: 2_617_000,
                rops: 112,
                tmus: 336,
            }),
        );
        assert_eq!(out[1].value, "887,0 Гтекс/с");
        out.clear();
        Raster::default().fillrates(&mut out, None);
        assert!(out.is_empty());
    }
    #[test]
    fn board_reference_requires_both_pci_ids_and_bios_and_keeps_measured_clocks() {
        let mut rows = vec![];
        reference(&mut rows, 0x1002, 0x2c02);
        reference(&mut rows, 0x10de, 0x2c03);
        assert!(rows.is_empty());
        let ids = [0x10de, 0x2c02, 0x53101462];
        board(&mut rows, ids);
        assert!(rows.is_empty());
        fact(
            &mut rows,
            "Адаптер",
            "Версия VBIOS",
            "98.03.6c.00.24",
            "NVIDIA NVML",
        );
        board(&mut rows, [0x10de, 0x2c02, 0x53111462]);
        assert_eq!(rows.len(), 1);
        fact(
            &mut rows,
            "Штатные частоты",
            "Boost Clock",
            "2700 МГц",
            "NVIDIA NVAPI",
        );
        board(&mut rows, ids);
        assert!(
            rows.iter()
                .any(|f| f.label == "UEFI (VBIOS)" && f.source.contains("справочный"))
        );
        assert_eq!(rows.iter().filter(|f| f.label == "Boost Clock").count(), 1);
        assert!(!rows.iter().any(|f| f.value == "2640 МГц"));
    }
    #[test]
    fn opaque_ids_and_absent_memory_are_not_presented_as_a_pci_id_or_zero() {
        let mut rows = vec![];
        ids(&mut rows, [0, 0, 0, 0], "DXGI");
        memory(&mut rows, [None, Some(0), None], "DXCore");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].value, "0 Б");
        ids(&mut rows, [0x12345678, 0x11223344, 0, 0], "DXGI");
        assert!(rows[1].label.contains("ACPI"));
        assert_eq!(rows[1].value, "12345678:11223344");
    }
}
