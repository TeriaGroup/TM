//! Factory profiles from a checked DIMM image. SPD says nothing about the running controller.
use super::Dimm;
#[derive(Clone, Debug)]
pub struct Module {
    pub slot: String,
    pub part: String,
    pub serial: String,
    pub rows: Vec<(String, String)>,
}
impl Module {
    pub fn matches(&self, d: &Dimm, installed: &[Dimm], all: &[Module]) -> bool {
        fn same(a: &Module, b: &Dimm) -> bool {
            if b.empty {
                return false;
            }
            if !a.serial.is_empty() && !b.serial.is_empty() {
                a.serial
                    .eq_ignore_ascii_case(b.serial.trim_start_matches("0x"))
                    && (a.part.is_empty()
                        || b.part.is_empty()
                        || a.part.eq_ignore_ascii_case(&b.part))
            } else {
                !a.part.is_empty() && a.part.eq_ignore_ascii_case(&b.part)
            }
        }
        same(self, d)
            && installed.iter().filter(|other| same(self, other)).count() == 1
            && all.iter().filter(|other| same(other, d)).count() == 1
    }
}
fn id(bytes: &[u8]) -> String {
    if bytes.iter().all(|b| *b == 0) || bytes.iter().all(|b| *b == 255) {
        return String::new();
    }
    bytes.iter().map(|b| format!("{b:02X}")).collect()
}
fn part(b: &[u8]) -> String {
    let b = b.split(|v| *v == 0).next().unwrap_or_default();
    if b.iter().all(|v| v.is_ascii_graphic() || *v == b' ') {
        String::from_utf8_lossy(b).trim().into()
    } else {
        String::new()
    }
}
fn jedec(m: &mut Module, ck: u32, values: [u32; 4], cl: impl Iterator<Item = u16>) {
    if !(60..=5000).contains(&ck) || values.iter().any(|v| !(200..=300_000).contains(v)) {
        return;
    }
    let ns = |v: u32| format!("{:.3}", v as f64 / 1000.).replace('.', ",");
    m.rows.push((
        "JEDEC · tCKmin".into(),
        crate::i18n::localize_units(format!("{} нс", ns(ck))),
    ));
    m.rows.push((
        "JEDEC · скорость по tCKmin".into(),
        crate::i18n::localize_units(format!("≈ {} МТ/с", (2_000_000 + ck / 2) / ck)),
    ));
    m.rows.push((
        "JEDEC · tAA / tRCD / tRP / tRAS".into(),
        crate::i18n::localize_units(format!(
            "{} / {} / {} / {} нс",
            ns(values[0]),
            ns(values[1]),
            ns(values[2]),
            ns(values[3])
        )),
    ));
    let list = cl.map(|v| v.to_string()).collect::<Vec<_>>();
    if !list.is_empty() {
        m.rows.push(("Поддерживаемые CL".into(), list.join(", ")))
    }
}
fn rated(m: &mut Module, label: String, r: spdr::RatedTimings) {
    let ck = r.cycle_time.0;
    if !(60..=5000).contains(&ck)
        || !(3..=250).contains(&r.cas_latency)
        || !(400..=32_000).contains(&r.data_rate_mt_s)
    {
        return;
    }
    let counts = [r.trcd.0, r.trp.0, r.tras.0].map(|v| (v + ck / 2) / ck);
    if counts.iter().any(|v| !(2..=1024).contains(v)) {
        return;
    }
    let mut text = crate::i18n::localize_units(format!(
        "{} МТ/с · {}–{}–{}–{}",
        r.data_rate_mt_s, r.cas_latency, counts[0], counts[1], counts[2]
    ));
    if (500..=2500).contains(&r.vdd.0) {
        text += &crate::i18n::localize_units(format!(" · VDD {} мВ", r.vdd.0));
    }
    m.rows.push((label, text));
}
pub fn decode(slot: &str, b: &[u8]) -> Option<Module> {
    let mut m = Module {
        slot: slot.into(),
        part: String::new(),
        serial: String::new(),
        rows: vec![],
    };
    match (b.get(2)?, b.len()) {
        (0x12, 1024) => {
            if !spdr::verify_base_crc(b).ok()?.matches {
                return None;
            }
            m.part = part(&b[521..551]);
            m.serial = id(&b[517..521]);
            let t = spdr::decode_timings(b).ok()?;
            jedec(
                &mut m,
                t.tckavg_min.0,
                [t.taa.0, t.trcd.0, t.trp.0, t.tras.0],
                t.supported_cas_latencies.iter(),
            );
            if b[642] == 0x30
                && let Ok(spdr::Xmp::Present {
                    header_crc,
                    profile1,
                    profile2,
                }) = spdr::decode_xmp(b)
                && header_crc.matches
            {
                for p in [profile1, profile2]
                    .into_iter()
                    .flatten()
                    .filter(|p| p.crc.matches)
                {
                    rated(&mut m, format!("XMP 3.0 №{}", p.profile_number), p.rated);
                }
                // The third factory profile shares its position with the EXPO block on hybrid DIMMs.
                if b[643] & 4 != 0
                    && &b[832..836] != b"EXPO"
                    && spdr::crc16(&b[832..894]) == u16::from_le_bytes([b[894], b[895]])
                {
                    let p = &b[832..896];
                    let word = |i: usize| u32::from(u16::from_le_bytes([p[i], p[i + 1]]));
                    let ck = word(5);
                    if (60..=5000).contains(&ck) {
                        let clocks = [13, 15, 17, 19].map(|i| (word(i) + ck / 2) / ck);
                        if clocks.iter().all(|c| (2..=512).contains(c)) {
                            let mut value = crate::i18n::localize_units(format!(
                                "≈ {} МТ/с · {}–{}–{}–{}",
                                (2_000_000 + ck / 2) / ck,
                                clocks[0],
                                clocks[1],
                                clocks[2],
                                clocks[3]
                            ));
                            let mv = u16::from(p[1] >> 5) * 1000 + u16::from(p[1] & 31) * 50;
                            if (500..=2500).contains(&mv) {
                                value += &crate::i18n::localize_units(format!(" · VDD {mv} мВ"));
                            }
                            m.rows.push(("XMP 3.0 №3".into(), value));
                        }
                    }
                }
            }
            if b[836] == 0x10
                && let Ok(spdr::Expo::Present {
                    block_crc,
                    profile1,
                    profile2,
                    ..
                }) = spdr::decode_expo(b)
                && block_crc.matches
            {
                for p in [profile1, profile2].into_iter().flatten() {
                    rated(&mut m, format!("EXPO №{}", p.profile_number), p.rated);
                }
            }
        }
        (0x0c, 512) => {
            if spdr::crc16(&b[..126]) != u16::from_le_bytes([b[126], b[127]]) || b[17] & 15 != 0 {
                return None;
            }
            m.part = part(&b[329..349]);
            m.serial = id(&b[325..329]);
            let ps =
                |m: u8, f: u8| u32::try_from(i32::from(m) * 125 + i32::from(f as i8)).unwrap_or(0);
            let base = if b[23] & 128 != 0 { 23 } else { 7 };
            let bits = u32::from_le_bytes(b[20..24].try_into().ok()?) & 0x3fff_ffff;
            jedec(
                &mut m,
                ps(b[18], b[125]),
                [
                    ps(b[24], b[123]),
                    ps(b[25], b[122]),
                    ps(b[26], b[121]),
                    ((u32::from(b[27] & 15) << 8) | u32::from(b[28])) * 125,
                ],
                (0..30)
                    .filter(|n| bits & (1u32 << n) != 0)
                    .map(|n| base + n),
            );
            if b[384..386] == [0x0c, 0x4a] && b[387] >> 4 == 2 {
                for (i, at) in [393, 440]
                    .into_iter()
                    .enumerate()
                    .filter(|(i, _)| b[386] & (1 << i) != 0)
                {
                    let p = &b[at..];
                    let ck = ps(p[3], p[38]);
                    if !(180..=3500).contains(&ck) {
                        continue;
                    }
                    let times = [
                        ps(p[8], p[37]),
                        ps(p[9], p[36]),
                        ps(p[10], p[35]),
                        ((u32::from(p[11] & 15) << 8) | u32::from(p[12])) * 125,
                    ];
                    let c = times.map(|t| (t + ck / 2) / ck);
                    if c.iter().any(|t| !(2..=512).contains(t)) {
                        continue;
                    }
                    let mv = u32::from(p[0] >> 7) * 1000 + u32::from(p[0] & 127) * 10;
                    let mut val = crate::i18n::localize_units(format!(
                        "≈ {} МТ/с · {}–{}–{}–{}",
                        (2_000_000 + ck / 2) / ck,
                        c[0],
                        c[1],
                        c[2],
                        c[3]
                    ));
                    if (700..=2200).contains(&mv) {
                        val += &crate::i18n::localize_units(format!(" · VDD {mv} мВ"));
                    }
                    m.rows.push((format!("XMP 2.0 №{}", i + 1), val));
                }
            }
        }
        _ => return None,
    }
    (!m.rows.is_empty()).then_some(m)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ddr4_separates_fine_timebase_profile_from_jedec_and_rejects_corruption() {
        let mut b = [0u8; 512];
        b[2] = 12;
        b[18] = 10;
        b[20] = 0b1000;
        b[24..27].fill(110);
        b[28] = 240;
        b[325..329].copy_from_slice(&[0xab, 0xcd, 0, 1]);
        b[329..333].copy_from_slice(b"TEST");
        b[384..388].copy_from_slice(&[12, 74, 1, 0x20]);
        let p = &mut b[393..];
        p[0] = 0xa3;
        p[3] = 5;
        p[8..11].fill(80);
        p[12] = 180;
        let crc = spdr::crc16(&b[..126]);
        b[126..128].copy_from_slice(&crc.to_le_bytes());
        let d = decode("DIMM", &b).unwrap();
        assert_eq!(d.serial, "ABCD0001");
        assert!(d.rows.iter().any(|(k, v)| k == "XMP 2.0 №1"
            && v.contains("3200 МТ/с · 16–16–16–36")
            && v.ends_with("1350 мВ")));
        b[25] ^= 1;
        assert!(decode("DIMM", &b).is_none());
        assert!(decode("DIMM", &b[..480]).is_none());
    }
}
