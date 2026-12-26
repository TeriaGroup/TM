use super::grid;
use eframe::egui::{self, Ui};
use std::{collections::BTreeSet, time::Instant};
use tm_windows::i18n::{fmt_tr, tr};
use tm_windows::performance::{
    Resource, Unit,
    memory::{PMIC_SOURCE, PRIMARY_TIMINGS, SECONDARY_TIMINGS, SMU_SOURCE, UMC_SOURCE},
};

fn ratio(clocks: [Option<f64>; 3]) -> Option<String> {
    let [Some(m), Some(u), Some(f)] = clocks else {
        return None;
    };
    if ![m, u, f].into_iter().all(|v| v.is_finite() && v > 0.) {
        return None;
    }
    let (u, f) = (u / m, f / m);
    // Prefer a short exact ratio. Do not silently snap unequal clocks to a nominal divider.
    for a in 1..=16 {
        let (b, c) = (u * f64::from(a), f * f64::from(a));
        if [b, c]
            .iter()
            .all(|x| x.round() > 0. && (x - x.round()).abs() < 1e-8)
        {
            return Some(format!("{a} : {b:.0} : {c:.0}"));
        }
    }
    Some(format!("≈ 1 : {u:.3} : {f:.3}").replace('.', ","))
}

type Pairs = Vec<(String, String)>;
enum Rows {
    Values(Pairs),
    Channels(Vec<(&'static str, [String; 2])>),
}
struct Section {
    title: &'static str,
    source: &'static str,
    empty: &'static str,
    rows: Rows,
}
impl Section {
    fn values(title: &'static str, source: &'static str, rows: Pairs, empty: &'static str) -> Self {
        Self {
            title,
            source,
            rows: Rows::Values(rows),
            empty,
        }
    }
    fn empty(&self) -> bool {
        match &self.rows {
            Rows::Values(v) => v.is_empty(),
            Rows::Channels(v) => v.is_empty(),
        }
    }
    fn has_reading(&self) -> bool {
        match &self.rows {
            Rows::Values(v) => v.iter().any(|(_, value)| value != "—"),
            Rows::Channels(v) => !v.is_empty(),
        }
    }
    fn report(&self, out: &mut Vec<String>) {
        out.push(format!("{} · {}", self.title, self.source));
        if self.empty() {
            out.push(self.empty.into());
            return;
        }
        match &self.rows {
            Rows::Values(rows) => out.extend(rows.iter().map(|(k, v)| format!("{k}\t{v}"))),
            Rows::Channels(rows) => {
                out.push("Тайминг\tКанал A\tКанал B".into());
                out.extend(rows.iter().map(|(k, [a, b])| format!("{k}\t{a}\t{b}")));
            }
        }
    }
    fn show(&self, ui: &mut Ui) {
        ui.add_space(5.);
        ui.horizontal_wrapped(|ui| {
            ui.strong(self.title);
            ui.weak(self.source);
        });
        if self.empty() {
            ui.weak(self.empty);
            return;
        }
        match &self.rows {
            Rows::Values(rows) => grid(
                ui,
                self.title,
                rows.iter().map(|(k, v)| (k.as_str(), v.clone())),
            ),
            Rows::Channels(rows) => {
                let width = ((ui.available_width() - 16.) / 3.).max(1.);
                egui::Grid::new(self.title)
                    .num_columns(3)
                    .striped(true)
                    .min_col_width(width.min(84.))
                    .max_col_width(width)
                    .spacing([8., 4.])
                    .show(ui, |ui| {
                        for h in ["Тайминг", "Канал A", "Канал B"] {
                            ui.weak(h);
                        }
                        ui.end_row();
                        for (k, [a, b]) in rows {
                            ui.label(*k);
                            for v in [a, b] {
                                ui.add(egui::Label::new(v.as_str()).selectable(true).wrap());
                            }
                            ui.end_row();
                        }
                    });
            }
        }
    }
}

fn sections(r: &Resource) -> Vec<Section> {
    let d = &r.diagnostics;
    let now = Instant::now();
    let fresh = d.memory_live_until.is_some_and(|t| t >= now);
    sensor_sections(
        &d.sensors,
        d.controller_live_until.map_or(fresh, |t| t >= now),
        fresh,
    )
}
fn sensor_sections(
    sensors: &[tm_windows::performance::diagnostics::Sensor],
    controller_live: bool,
    pmic_live: bool,
) -> Vec<Section> {
    let get = |key: &str, unit, source| {
        let current = if source == PMIC_SOURCE {
            pmic_live
        } else {
            controller_live
        };
        if !current {
            return None;
        }
        let s = sensors.iter().find(|s| s.series.key == key)?;
        (s.source == source && s.series.unit == unit)
            .then_some(s.series.value)
            .flatten()
    };
    let clocks =
        ["ram-smu-MCLK", "ram-smu-UCLK", "ram-smu-FCLK"].map(|k| get(k, Unit::Mhz, SMU_SOURCE));
    let mut frequencies: Pairs = [
        "MCLK · память",
        "UCLK · контроллер",
        "FCLK · Infinity Fabric",
    ]
    .into_iter()
    .zip(clocks)
    .map(|(k, v)| (k.into(), Unit::Mhz.format(v)))
    .collect();
    frequencies.push((
        "MCLK : UCLK : FCLK".into(),
        ratio(clocks).unwrap_or_else(|| "—".into()),
    ));
    let pmics: BTreeSet<_> = sensors
        .iter()
        .filter(|s| pmic_live && s.source == PMIC_SOURCE)
        .filter_map(|s| Some(s.series.key.strip_prefix("ram-pmic-")?.rsplit_once('-')?.0))
        .collect();
    let mut rails = vec![];
    for slot in pmics {
        for rail in ["VDD", "VDDQ", "VPP"] {
            let v = get(&format!("ram-pmic-{slot}-{rail}"), Unit::Volts, PMIC_SOURCE);
            rails.push((format!("{slot} · {rail}"), Unit::Volts.format(v)));
        }
    }
    let timings = |title, keys: &[&'static str]| Section {
        title,
        source: UMC_SOURCE,
        empty: "Контроллер не сообщил эти тайминги.",
        rows: Rows::Channels(
            keys.iter()
                .filter_map(|&k| {
                    let v = ["A", "B"]
                        .map(|ch| get(&format!("timing-umc-{ch}-{k}"), Unit::Cycles, UMC_SOURCE));
                    v.iter()
                        .any(Option::is_some)
                        .then(|| (k, v.map(|n| Unit::Cycles.format(n))))
                })
                .collect(),
        ),
    };
    let mut groups = vec![
        Section::values("Частоты", SMU_SOURCE, frequencies, ""),
        Section::values(
            "Напряжение контроллера",
            SMU_SOURCE,
            vec![(
                "VDDCR_SOC".into(),
                Unit::Volts.format(get("ram-smu-VSOC", Unit::Volts, SMU_SOURCE)),
            )],
            "",
        ),
        Section::values(
            "Напряжения модулей",
            PMIC_SOURCE,
            rails,
            "Нет измерений VDD, VDDQ и VPP от модулей DDR5.",
        ),
        timings("Первичные тайминги", PRIMARY_TIMINGS),
        timings("Вторичные тайминги", SECONDARY_TIMINGS),
    ];
    for (prefix, title) in [
        ("timing-", "Тайминги по данным UEFI"),
        ("bios-", "Настройки UEFI"),
    ] {
        let rows: Pairs = sensors
            .iter()
            .filter(|s| s.source == "TM · AMD UEFI" && s.series.key.starts_with(prefix))
            .map(|s| (s.series.label.clone(), s.series.unit.format(s.series.value)))
            .collect();
        if !rows.is_empty() {
            groups.push(Section::values(title, "TM · AMD UEFI", rows, ""));
        }
    }
    groups
}

pub(super) fn report(r: &Resource, out: &mut Vec<String>) {
    for group in sections(r) {
        group.report(out);
    }
    if let Some(last) = &r.diagnostics.last_memory {
        out.push(fmt_tr(
            "Последний снимок службы · {0} с назад (не текущие значения)",
            &[age(last.sampled_ms).to_string()],
        ));
        out.extend(last.sensors.iter().map(|s| {
            format!(
                "{}\t{}\t{}",
                s.series.label,
                s.series.unit.format(s.series.value),
                s.source
            )
        }));
    }
}
pub(super) fn age(stamp: u64) -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        .saturating_sub(stamp / 1000)
}
pub(super) fn show(ui: &mut Ui, r: &Resource) {
    ui.label(tm_fluent::section(ui, tr("Режим контроллера"), 18.));
    ui.weak(
        "Частоты сообщает SMU для всего контроллера. Прочерк означает, что свежего показания нет.",
    )
    .on_hover_text("Значения в МГц берутся из одного снимка SMU, без поправки на внешний BCLK.");
    for remaining in [
        r.diagnostics.memory_live_until,
        r.diagnostics.controller_live_until,
    ]
    .into_iter()
    .flatten()
    .filter_map(|t| t.checked_duration_since(Instant::now()))
    {
        ui.ctx().request_repaint_after(remaining);
    }
    let groups = sections(r);
    let live = groups.iter().any(Section::has_reading);
    if !live {
        ui.label(tr("Свежих показаний контроллера нет. Настроенный режим выбранного модуля указан выше по данным SMBIOS."));
    }
    for group in groups.iter().filter(|g| g.has_reading()) {
        group.show(ui);
    }
    if let Some(last) = &r.diagnostics.last_memory {
        egui::CollapsingHeader::new(fmt_tr(
            "Последний снимок службы · {0} с назад",
            &[age(last.sampled_ms).to_string()],
        ))
        .id_salt("previous-memory-readings")
        .default_open(!live)
        .show(ui, |ui| {
            ui.weak(tr("Это значения на момент последнего общего опроса."));
            for group in sensor_sections(&last.sensors, true, true)
                .iter()
                .filter(|g| g.has_reading())
            {
                group.show(ui);
            }
        });
    }
    if let Some(stamp) = r.diagnostics.firmware_at_ms
        && r.diagnostics
            .sensors
            .iter()
            .any(|s| s.source == "TM · AMD UEFI")
    {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        ui.weak(fmt_tr(
            "Прошивка опрошена {0} с назад",
            &[now.saturating_sub(stamp / 1000).to_string()],
        ));
    }
}
