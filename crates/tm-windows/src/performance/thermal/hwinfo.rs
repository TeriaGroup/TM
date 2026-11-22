//! Last-resort readings from the local HWiNFO Sensors Shared Memory v2 feed.
//! Use original names and current values; display aliases and session maxima are not sensor IDs.
use super::{Kind, Resource, Unit};
use std::{
    borrow::Cow,
    ops::Range,
    time::{SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::Globalization::{CP_ACP, MultiByteToWideChar};
mod mapping;
#[cfg(test)]
mod tests;

const HEADER: usize = 44;
const CAP: usize = 4 * 1024 * 1024;
const SOURCE: &str = "HWiNFO · Shared Memory";

fn u32_at(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes(b[i..i + 4].try_into().unwrap())
}
struct Section {
    bytes: Range<usize>,
    stride: usize,
}
impl Section {
    fn read(h: &[u8], i: usize, minimum: usize, max_count: usize) -> Option<Self> {
        let start = u32_at(h, i) as usize;
        let stride = u32_at(h, i + 4) as usize;
        let count = u32_at(h, i + 8) as usize;
        if start < HEADER || stride < minimum || !(1..=max_count).contains(&count) {
            return None;
        }
        let end = start.checked_add(stride.checked_mul(count)?)?;
        (end <= CAP).then_some(Self {
            bytes: start..end,
            stride,
        })
    }
    fn rows<'a>(&self, data: &'a [u8]) -> Option<std::slice::ChunksExact<'a, u8>> {
        Some(data.get(self.bytes.clone())?.chunks_exact(self.stride))
    }
}
struct Layout {
    groups: Section,
    readings: Section,
}
impl Layout {
    fn read(h: &[u8], now: u64) -> Option<Self> {
        if h.len() < HEADER || &h[..4] != b"HWiS" || u32_at(h, 4) != 2 {
            return None;
        }
        let stamp = u64::from_le_bytes(h[12..20].try_into().ok()?);
        if stamp == 0 || now.checked_sub(stamp)? > 15 {
            return None;
        }
        let groups = Section::read(h, 20, 264, 1024)?;
        let readings = Section::read(h, 32, 316, 8192)?;
        (groups.bytes.end <= readings.bytes.start || readings.bytes.end <= groups.bytes.start)
            .then_some(Self { groups, readings })
    }
    fn length(&self) -> usize {
        self.groups.bytes.end.max(self.readings.bytes.end)
    }
}
fn text(b: &[u8]) -> Cow<'_, str> {
    let b = b.split(|&v| v == 0).next().unwrap_or_default();
    if let Ok(s) = std::str::from_utf8(b) {
        return Cow::Borrowed(s.trim());
    }
    // The original fixed-width fields are ANSI. The appended UTF-8 fields can be user aliases.
    let mut w = [0u16; 128];
    let n = unsafe {
        MultiByteToWideChar(
            CP_ACP,
            0,
            b.as_ptr(),
            b.len() as i32,
            w.as_mut_ptr(),
            w.len() as i32,
        )
    };
    Cow::Owned(String::from_utf16_lossy(&w[..n as usize]).trim().to_owned())
}
fn group(name: &str) -> Option<(u32, &str)> {
    let rest = name
        .strip_prefix("GPU [#")
        .or_else(|| name.strip_prefix("ГП [#"))?;
    let (number, desc) = rest.split_once("]:")?;
    let model = desc.split(':').next()?.trim().split(" (").next()?.trim();
    (!model.is_empty()).then_some((number.parse().ok()?, model))
}
#[derive(Default)]
struct Candidate {
    value: Option<f64>,
    ambiguous: bool,
}
impl Candidate {
    fn offer(&mut self, v: f64) {
        self.ambiguous |= self.value.replace(v).is_some();
    }
    fn unique(self) -> Option<f64> {
        self.value.filter(|_| !self.ambiguous)
    }
}
fn apply(data: &[u8], now: u64, rs: &mut [Resource]) -> Option<()> {
    let layout = Layout::read(data, now)?;
    let groups: Vec<_> = layout
        .groups
        .rows(data)?
        .map(|g| {
            let name = text(&g[8..136]);
            group(&name).map(|(n, model)| (n, model.to_owned()))
        })
        .collect();
    let readings = layout.readings.rows(data)?;
    for i in 0..rs.len() {
        let r = &rs[i];
        if !needs_fallback(r)
            || rs
                .iter()
                .filter(|other| {
                    other.kind == Kind::Gpu && other.model.eq_ignore_ascii_case(&r.model)
                })
                .count()
                != 1
        {
            continue;
        }
        let matches_model = |model: &str| r.model.eq_ignore_ascii_case(model);
        let mut ids = groups
            .iter()
            .flatten()
            .filter(|(_, m)| matches_model(m))
            .map(|g| g.0);
        let Some(id) = ids.next() else { continue };
        // #n belongs to HWiNFO, not DXGI. It only disambiguates groups within this publication.
        if ids.any(|other| other != id) {
            continue;
        }
        let mut hot = Candidate::default();
        let mut input = Candidate::default();
        for row in readings.clone() {
            let ty = u32_at(row, 0);
            if !matches!(ty, 1 | 2)
                || !groups
                    .get(u32_at(row, 4) as usize)
                    .and_then(Option::as_ref)
                    .is_some_and(|(n, model)| *n == id && matches_model(model))
            {
                continue;
            }
            let v = f64::from_le_bytes(row[284..292].try_into().ok()?);
            let label = text(&row[12..140]).to_lowercase();
            // Older publications use the single-byte degree symbol even on UTF-8 Windows.
            let raw_unit = &row[268..284];
            let unit = text(raw_unit.strip_prefix(&[0xb0]).unwrap_or(raw_unit));
            match (ty, label.as_str()) {
                (
                    1,
                    "gpu hot spot temperature"
                    | "gpu hotspot temperature"
                    | "gpu hot spot"
                    | "gpu hotspot"
                    | "температура горячей точки гп"
                    | "температура горячей точки gpu"
                    | "температура горячей точки графического процессора",
                ) => {
                    let c = match unit.as_ref() {
                        "°C" | "C" | "°С" | "С" => v,
                        "°F" | "F" => (v - 32.) / 1.8,
                        _ => continue,
                    };
                    if (-80.0..=200.).contains(&c) {
                        hot.offer(c);
                    }
                }
                (
                    2,
                    "gpu 16-pin hvpwr voltage"
                    | "gpu 16-pin 12vhpwr voltage"
                    | "gpu 12vhpwr voltage"
                    | "12vhpwr voltage"
                    | "gpu 12v-2x6 voltage"
                    | "напряжение 12vhpwr"
                    | "напряжение 16-контактного разъёма hvpwr",
                ) if matches!(unit.as_ref(), "V" | "В") && v > 0. && v <= 20. => input.offer(v),
                _ => (),
            }
        }
        let d = &mut rs[i].diagnostics;
        if let Some(c) = hot.unique() {
            d.sensor("gpu-hotspot", "Hotspot GPU", Unit::Celsius, c, SOURCE);
        }
        if let Some(v) = input.unique()
            && d.connector_inputs().next().is_none()
        {
            d.sensor(
                "rail-input-hvpwr-v",
                "Напряжение разъёма питания",
                Unit::Volts,
                v,
                SOURCE,
            );
        }
    }
    Some(())
}
fn needs_fallback(r: &Resource) -> bool {
    r.kind == Kind::Gpu
        && !r.diagnostics.linked_gpu
        && r.diagnostics.vendor == Some(0x10de)
        && (r.diagnostics.get("gpu-hotspot").is_none()
            || r.diagnostics.connector_inputs().next().is_none())
}
pub(super) fn sample(rs: &mut [Resource]) {
    if rs.iter().any(needs_fallback)
        && let Ok(t) = SystemTime::now().duration_since(UNIX_EPOCH)
        && let Some(data) = mapping::snapshot(
            r"Global\HWiNFO_SENS_SM2",
            r"Global\HWiNFO_SM2_MUTEX",
            t.as_secs(),
        )
    {
        apply(&data, t.as_secs(), rs);
    }
}
