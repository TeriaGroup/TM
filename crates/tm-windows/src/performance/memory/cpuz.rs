//! A CPU-Z text report is a dated snapshot. Keep its controller timings and each SPD table separate.
use super::Dimm;
#[derive(Default, Clone, Debug)]
pub struct Module {
    pub slot: String,
    pub part: String,
    pub serial: String,
    pub mib: Option<u64>,
    pub profiles: Vec<(String, String)>,
    pub settings: Vec<(String, String)>,
}
#[derive(Debug, Default)]
pub struct Report {
    pub active: Vec<(String, String)>,
    pub modules: Vec<Module>,
}
const ACTIVE: &[(&str, &str)] = &[
    ("CAS# latency (CL)", "CL"),
    ("RAS# to CAS# delay (tRCD)", "tRCD"),
    ("RAS# Precharge (tRP)", "tRP"),
    ("Cycle Time (tRAS)", "tRAS"),
    ("Bank Cycle Time (tRC)", "tRC"),
    ("Row Refresh Cycle Time (tRFC)", "tRFC"),
    ("Command Rate (CR)", "Command Rate"),
    ("Memory Frequency", "Частота DRAM"),
    ("DRAM Frequency", "Частота DRAM"),
];
fn value<'a>(s: &'a str, key: &str) -> Option<&'a str> {
    let (first, rest) = s.split_at_checked(key.len())?;
    (first.eq_ignore_ascii_case(key) && rest.starts_with(char::is_whitespace))
        .then(|| rest.trim())
        .filter(|v| !v.is_empty())
}
pub fn parse(input: &str) -> Result<Report, &'static str> {
    if input.len() > 8 * 1024 * 1024 {
        return Err("Отчёт больше 8 МиБ.");
    }
    let mut out = Report::default();
    let mut section = 0;
    let mut profile = String::new();
    for line in input.lines() {
        let s = line.trim_matches([' ', '\t', '\r', '\u{feff}']);
        if s.is_empty() || s.len() > 1024 || s.bytes().all(|b| b == b'-') {
            continue;
        }
        if s.eq_ignore_ascii_case("Chipset") || s.eq_ignore_ascii_case("Memory Timings") {
            section = 1;
            continue;
        }
        if s.eq_ignore_ascii_case("Memory SPD") {
            section = 2;
            continue;
        }
        if [
            "DMI",
            "Monitoring",
            "Display Adapters",
            "Graphics",
            "Storage",
            "Processors Information",
            "PCI Devices",
            "Software",
            "USB Devices",
            "Memory SPD Dump",
        ]
        .iter()
        .any(|v| s.eq_ignore_ascii_case(v))
        {
            section = 0;
            continue;
        }
        if section == 1 {
            for &(field, key) in ACTIVE {
                if let Some(v) = value(s, field)
                    && !out.active.iter().any(|(k, _)| k == key)
                {
                    out.active.push((key.into(), v.into()));
                }
            }
            continue;
        }
        if section != 2 {
            continue;
        }
        if let Some(n) = value(s, "DIMM #").and_then(|s| s.parse::<u16>().ok()) {
            if out.modules.len() >= 256 {
                return Err("Слишком много модулей в отчёте.");
            }
            out.modules.push(Module {
                slot: format!("DIMM #{n}"),
                ..Default::default()
            });
            profile.clear();
            continue;
        }
        let Some(m) = out.modules.last_mut() else {
            continue;
        };
        if let Some(v) = value(s, "Part number") {
            m.part = v.into()
        } else if let Some(v) = value(s, "Serial number") {
            m.serial = v.split_whitespace().next().unwrap_or("").into()
        } else if let Some(v) = value(s, "Size").or_else(|| value(s, "Module Size")) {
            let mut p = v.split_whitespace();
            let n = p.next().and_then(|n| n.parse::<u64>().ok());
            m.mib = match p.next() {
                Some("MBytes" | "MB") => n,
                Some("GBytes" | "GB") => n.and_then(|n| n.checked_mul(1024)),
                _ => None,
            };
        } else if let Some(kind) = ["XMP", "EXPO"].into_iter().find(|kind| {
            let title = format!("{kind} profile");
            s.eq_ignore_ascii_case(&title) || value(s, &title).is_some()
        }) {
            let title = format!("{kind} profile");
            profile = match value(s, &title) {
                Some(v) if !v.to_ascii_uppercase().starts_with(kind) => format!("{kind} {v}"),
                Some(v) => v.into(),
                None => kind.into(),
            };
        } else if let Some((kind, rest)) = s.split_once(" #")
            && ["JEDEC", "XMP", "EXPO"].contains(&kind)
            && let Some((n, v)) = rest.split_once(char::is_whitespace)
            && n.parse::<u16>().is_ok()
            && v.contains('@')
            && m.profiles.len() < 256
        {
            let prefix = if kind != "JEDEC" && !profile.is_empty() && profile != kind {
                format!("{profile} · ")
            } else {
                String::new()
            };
            m.profiles
                .push((format!("{prefix}{kind} #{n}"), v.trim().into()));
        } else if m.settings.len() < 128 {
            for (k, label) in [
                ("Nominal Voltage", "Номинальное напряжение"),
                ("Max bandwidth", "Паспортный режим"),
                ("VDD Voltage", "VDD"),
                ("VDDQ Voltage", "VDDQ"),
                ("VPP Voltage", "VPP"),
                ("Voltage level", "Напряжение"),
            ] {
                if let Some(v) = value(s, k) {
                    let field = if profile.is_empty() {
                        label.into()
                    } else {
                        format!("{profile} · {label}")
                    };
                    m.settings.push((field, v.into()));
                    break;
                }
            }
        }
    }
    if out.active.is_empty() && out.modules.iter().all(|m| m.profiles.is_empty()) {
        Err(
            "В TXT не найдены тайминги Chipset или таблицы Memory SPD. В CPU-Z выберите Tools → Save Report as .TXT.",
        )
    } else {
        Ok(out)
    }
}
fn serial(s: &str) -> Option<String> {
    let s = s
        .trim()
        .trim_start_matches("0x")
        .trim_start_matches("0X")
        .to_ascii_uppercase();
    (!s.is_empty()
        && !["UNKNOWN", "NONE", "N/A", "-"].contains(&s.as_str())
        && !s.bytes().all(|b| b == b'0')
        && !s.bytes().all(|b| b == b'F'))
    .then_some(s)
}
impl Report {
    pub fn matching(&self, d: &Dimm, installed: &[Dimm]) -> Option<usize> {
        // Only a unique module may be attached to a real slot. Printed slot numbers are not SMBIOS handles.
        let same = |m: &Module, d: &Dimm| {
            !d.empty
                && match (serial(&m.serial), serial(&d.serial)) {
                    (Some(a), Some(b)) => {
                        a == b
                            && (m.part.is_empty()
                                || d.part.is_empty()
                                || m.part.eq_ignore_ascii_case(&d.part))
                            && m.mib.zip(d.capacity).is_none_or(|(m, b)| m == b >> 20)
                    }
                    _ => {
                        !m.part.is_empty()
                            && m.part.eq_ignore_ascii_case(&d.part)
                            && m.mib.zip(d.capacity).is_some_and(|(m, b)| m == b >> 20)
                    }
                }
        };
        let mut hits = self.modules.iter().enumerate().filter(|(_, m)| same(m, d));
        let (i, m) = hits.next()?;
        (hits.next().is_none() && installed.iter().filter(|d| same(m, d)).count() == 1).then_some(i)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn identical_dimms_require_unique_identity_and_spd_is_not_active() {
        let t = "Chipset\nCAS# latency (CL)\t30.0\nMemory SPD\nDIMM #\t1\nPart number\tA\nSize\t32768 MBytes\nSerial number\t0x1234\nJEDEC #1\t38-38-38-76 @ 2400 MHz\nXMP profile\tXMP-6000\nXMP #1\t30-38-38-96 @ 3000 MHz (1.35 Volts)\nDIMM #\t2\nPart number\tA\nSize\t32768 MBytes\nSerial number\t0x2345\nEXPO #1\t32-38-38-96 @ 3000 MHz\nDMI\nCAS# latency (CL)\t99";
        let r = parse(t).unwrap();
        assert_eq!(r.active, [("CL".into(), "30.0".into())]);
        assert_eq!(r.modules[0].profiles.len(), 2);
        let mut a = Dimm {
            part: "A".into(),
            capacity: Some(32 << 30),
            serial: "1234".into(),
            ..Default::default()
        };
        let mut b = a.clone();
        b.serial = "2345".into();
        assert_eq!(r.matching(&b, &[a.clone(), b.clone()]), Some(1));
        a.serial.clear();
        b.serial.clear();
        assert_eq!(r.matching(&a, &[a.clone(), b]), None);
        assert!(parse("no timing data").is_err());
    }
    #[test]
    fn voltages_belong_to_the_profile_and_never_become_live_controller_settings() {
        let r=parse("Memory SPD\nDIMM #\t1\nNominal Voltage\t1.10 Volts\nJEDEC #7\t42.0-40-40-77-117 @ 2400 MHz\nEXPO profile\nVDD Voltage\t1.350 Volts\nVPP Voltage\t1.800 Volts\nEXPO timings table\tCL-tRCD-tRP-tRAS-tRC @ frequency\nEXPO #1\t36.0-36-36-76-112 @ 3000 MHz").unwrap();
        assert!(r.active.is_empty());
        assert_eq!(r.modules[0].profiles.len(), 2);
        assert_eq!(
            r.modules[0].settings,
            [
                ("Номинальное напряжение".into(), "1.10 Volts".into()),
                ("EXPO · VDD".into(), "1.350 Volts".into()),
                ("EXPO · VPP".into(), "1.800 Volts".into())
            ]
        );
    }
}
