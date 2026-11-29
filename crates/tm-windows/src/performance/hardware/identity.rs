use super::Hardware;
use crate::performance::{
    diagnostics::{Fact, fact},
    format_cache_capacity,
};
use std::collections::BTreeMap;
use windows_sys::Win32::System::SystemInformation::{CacheData, CacheInstruction, CacheUnified};
use winreg::{RegKey, enums::HKEY_LOCAL_MACHINE};

fn family_model(sig: u32, vendor: &str) -> (u32, u32, u32) {
    let family = (sig >> 8) & 15;
    let ext_model = family == 15 || family == 6 && vendor == "GenuineIntel";
    (
        family + if family == 15 { (sig >> 20) & 255 } else { 0 },
        ((sig >> 4) & 15) | if ext_model { (sig >> 12) & 0xf0 } else { 0 },
        sig & 15,
    )
}
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
fn identification(out: &mut Vec<Fact>) {
    #[cfg(target_arch = "x86")]
    use std::arch::x86::__cpuid;
    #[cfg(target_arch = "x86_64")]
    use std::arch::x86_64::__cpuid;
    let root = __cpuid(0);
    let bytes = [root.ebx, root.edx, root.ecx]
        .map(u32::to_le_bytes)
        .concat();
    let vendor = String::from_utf8_lossy(&bytes);
    fact(out, "Процессор", "Производитель CPUID", &vendor, "CPUID.0");
    if root.eax >= 1 {
        let sig = __cpuid(1).eax;
        let (f, m, s) = family_model(sig, &vendor);
        fact(
            out,
            "Процессор",
            "Сигнатура",
            format!("0x{sig:08X}"),
            "CPUID.1",
        );
        fact(
            out,
            "Процессор",
            "Семейство / модель / степпинг",
            format!("{f:02X}h / {m:02X}h / {s}"),
            "CPUID.1",
        );
    }
    macro_rules! features { ($($flag:tt => $label:literal),+)=>{{
        let mut flags=Vec::new(); $(if std::is_x86_feature_detected!($flag) {flags.push($label);})+ flags
    }}}
    let flags = features!("sse2"=>"SSE2","sse3"=>"SSE3","ssse3"=>"SSSE3","sse4.1"=>"SSE4.1","sse4.2"=>"SSE4.2",
        "aes"=>"AES","avx"=>"AVX","avx2"=>"AVX2","fma"=>"FMA","bmi1"=>"BMI1","bmi2"=>"BMI2","avx512f"=>"AVX-512F","sha"=>"SHA");
    fact(
        out,
        "Процессор",
        "Инструкции, доступные процессу",
        flags.join(", "),
        "CPU / ОС",
    );
}
pub(super) fn profile(hw: &Hardware, caches: BTreeMap<(usize, i32, u32, u16), usize>) -> Vec<Fact> {
    let mut out = Vec::new();
    fact(&mut out, "Процессор", "Модель", &hw.cpu, "Windows");
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    identification(&mut out);
    for (label, count) in [
        ("Сокеты", hw.sockets),
        ("Физические ядра", hw.cores),
        ("Логические процессоры", crate::logical_cpus() as usize),
    ] {
        if count > 0 {
            fact(&mut out, "Топология", label, count, "Windows");
        }
    }
    if hw.core_classes.len() > 1 && hw.core_classes.values().sum::<usize>() == hw.cores {
        for (class, count) in &hw.core_classes {
            let label = if Some(class) == hw.core_classes.keys().next_back() {
                format!("Класс {class} · самые производительные ядра")
            } else if Some(class) == hw.core_classes.keys().next() {
                format!("Класс {class} · самые энергоэффективные ядра")
            } else {
                format!("Класс {class} · промежуточный")
            };
            fact(
                &mut out,
                "Топология",
                label,
                format!("Ядер: {count}"),
                "Топология Windows",
            );
        }
    }
    for ((level, kind, bytes, line), count) in caches {
        let kind = if kind == CacheData {
            "данные"
        } else if kind == CacheInstruction {
            "инструкции"
        } else if kind == CacheUnified {
            "общий"
        } else {
            continue;
        };
        let mut value = format!("{count} × {}", format_cache_capacity(bytes.into()));
        if line != 0 {
            value.push_str(&format!(" · линия {line} Б"));
        }
        fact(
            &mut out,
            "Кэш",
            format!("L{level} · {kind}"),
            value,
            "Топология Windows",
        );
    }
    if let Ok(key) =
        RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(r"HARDWARE\DESCRIPTION\System\BIOS")
    {
        for (label, name) in [
            ("Производитель платы", "BaseBoardManufacturer"),
            ("Модель платы", "BaseBoardProduct"),
            ("Версия платы", "BaseBoardVersion"),
            ("Производитель BIOS", "BIOSVendor"),
            ("Версия BIOS", "BIOSVersion"),
            ("Дата BIOS", "BIOSReleaseDate"),
        ] {
            if let Ok(value) = key.get_value::<String, _>(name) {
                fact(&mut out, "Плата и BIOS", label, value, "Прошивка / Windows");
            }
        }
    }
    out
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cache_capacities_remain_exact_in_binary_units() {
        assert_eq!(format_cache_capacity(1280 << 10), "1,25 МиБ");
        assert_eq!(format_cache_capacity(96 << 20), "96 МиБ");
        assert_eq!(format_cache_capacity(1152 << 10), "1152 КиБ");
        assert_eq!(format_cache_capacity(1025), "1025 Б");
    }
    #[test]
    fn hybrid_profile_counts_physical_cores_without_guessing_vendor_core_names() {
        let mut hw = Hardware {
            cores: 12,
            core_classes: [(0, 8), (2, 4)].into(),
            ..Default::default()
        };
        let classes = |hw: &Hardware| {
            profile(hw, Default::default())
                .into_iter()
                .filter(|f| f.label.starts_with("Класс "))
                .collect::<Vec<_>>()
        };
        let rows = classes(&hw);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].value, "Ядер: 8");
        assert_eq!(rows[1].value, "Ядер: 4");
        hw.core_classes = [(0, 12)].into();
        assert!(classes(&hw).is_empty());
        hw.core_classes = [(0, 6), (1, 4)].into();
        assert!(classes(&hw).is_empty());
    }
    #[test]
    fn signatures_use_extended_model_and_family_only_when_defined() {
        assert_eq!(family_model(0x000906ea, "GenuineIntel"), (6, 0x9e, 10));
        assert_eq!(family_model(0x00a20f12, "AuthenticAMD"), (0x19, 0x21, 2));
        assert_eq!(family_model(0x000a0611, "AuthenticAMD"), (6, 1, 1));
    }
}
