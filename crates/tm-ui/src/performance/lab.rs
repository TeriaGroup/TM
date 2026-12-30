use super::{
    Histories, History, Theme, chart_for, disk_temperature,
    workspace::{ExperienceMode, PerformanceWorkspace, TileStyle},
};
use eframe::egui::{self, RichText, Ui};
use std::{collections::HashMap, time::Instant};
use tm_windows::i18n::{fmt_tr, tr};
use tm_windows::performance::{
    Kind, Resource, Snapshot, Unit,
    diagnostics::{DiskTemperatures, Smart},
};
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(super) enum Tab {
    #[default]
    Overview,
    Sensors,
    Profile,
    GraphicsTest,
    Stress,
}
#[derive(Default)]
pub(super) struct Views {
    pub(super) hotspot: super::hotspot::Tool,
    cpu: Tab,
    gpu: Tab,
    disk: Tab,
    curves: HashMap<String, String>,
    filters: HashMap<String, (String, Option<Unit>)>,
}
pub(super) fn window_stats(
    history: &History,
    at: Instant,
    seconds: u32,
) -> Option<(usize, [f64; 3])> {
    let window = std::time::Duration::from_secs(u64::from(seconds));
    let mut n = 0;
    let (mut min, mut mean, mut max) = (f64::INFINITY, 0., f64::NEG_INFINITY);
    for &(stamp, value) in history.iter().rev() {
        let Some(age) = at.checked_duration_since(stamp) else {
            continue;
        };
        if age > window {
            break;
        }
        if let Some(v) = value.filter(|v| v.is_finite()) {
            n += 1;
            min = min.min(v);
            max = max.max(v);
            mean += (v - mean) / n as f64;
        }
    }
    (n > 0).then_some((n, [min, mean, max]))
}
impl Views {
    pub fn set_tab(&mut self, kind: Kind, advanced: Tab) {
        match kind {
            Kind::Cpu => self.cpu = advanced,
            Kind::Gpu => self.gpu = advanced,
            Kind::Disk => self.disk = advanced,
            _ => (),
        }
    }
    pub fn selected(&self, kind: Kind) -> Tab {
        match kind {
            Kind::Cpu => self.cpu,
            Kind::Gpu => self.gpu,
            Kind::Disk => self.disk,
            _ => Tab::Overview,
        }
    }
    pub fn tabs(&mut self, ui: &mut Ui, kind: Kind, mode: ExperienceMode) -> Tab {
        let (value, tab) = match kind {
            Kind::Cpu => (&mut self.cpu, "Датчики"),
            Kind::Gpu => (&mut self.gpu, "Датчики"),
            Kind::Disk => (&mut self.disk, "SMART"),
            _ => return Tab::Overview,
        };
        let expert = mode == ExperienceMode::Expert;
        if !expert && !matches!(*value, Tab::Overview | Tab::Sensors) {
            *value = Tab::Overview;
        }
        ui.horizontal_wrapped(|ui| {
            tm_fluent::tab(ui, value, Tab::Overview, tr("Обзор"));
            if expert && matches!(kind, Kind::Cpu | Kind::Gpu) {
                tm_fluent::tab(ui, value, Tab::Profile, tr("Характеристики"));
            }
            tm_fluent::tab(ui, value, Tab::Sensors, tr(tab));
            if expert && kind == Kind::Gpu {
                tm_fluent::tab(ui, value, Tab::GraphicsTest, tr("3D-тест"));
            } else if expert && kind == Kind::Cpu {
                tm_fluent::tab(ui, value, Tab::Stress, tr("Стресс-тесты ПК"));
            }
        });
        ui.separator();
        *value
    }
    #[allow(clippy::too_many_arguments)]
    pub fn sensors(
        &mut self,
        ui: &mut Ui,
        r: &Resource,
        h: &Histories,
        at: Instant,
        span: u32,
        grid: bool,
        workspace: &mut PerformanceWorkspace,
        snapshot: &Snapshot,
    ) {
        let sensors = &r.diagnostics.sensors;
        let mut rows: Vec<_> = sensors.iter().collect();
        rows.sort_by_key(|m| {
            let s = &m.series.key;
            if s == "gpu-power" || s.starts_with("cpu-") && s.ends_with("-power") {
                0
            } else if s == "gpu-gfx-power" || s == "gpu-chip-power" || s == "gpu-reported-watts" {
                1
            } else if s == "gpu-hotspot" || s == "gpu-core-v" || s.starts_with("rail-input-") {
                2
            } else if s.contains("temp") || s.contains("ccd") || s.starts_with("rail-") {
                3
            } else {
                4
            }
        });
        ui.heading(if r.kind == Kind::Cpu {
            tr("Датчики процессора")
        } else {
            tr("Датчики видеокарты")
        });
        if r.kind == Kind::Gpu {
            self.hotspot.show(ui, r);
        }
        ui.weak(tr(
            "Выберите показатель для графика. Источник указан рядом с замером.",
        ));
        let (text, unit) = self.filters.entry(r.key.clone()).or_default();
        if !sensors.is_empty() || !text.is_empty() || unit.is_some() {
            ui.horizontal_wrapped(|ui| {
                let id = ui.make_persistent_id(("sensor-search", &r.key));
                tm_fluent::search_field(
                    ui,
                    id,
                    text,
                    "Название или источник датчика",
                    |ui, input| {
                        ui.add(
                            input
                                .hint_text("Название или источник датчика")
                                .desired_width(ui.available_width().min(220.)),
                        )
                    },
                );
                let types = [
                    (Unit::Celsius, "Температура"),
                    (Unit::Volts, "Напряжение"),
                    (Unit::Watts, "Мощность"),
                    (Unit::Mhz, "Частота"),
                    (Unit::Amps, "Ток"),
                    (Unit::Rpm, "Обороты"),
                    (Unit::Percent, "Проценты"),
                    (Unit::Bytes, "Объём"),
                    (Unit::BytesPerSecond, "Скорость в байтах"),
                    (Unit::BitsPerSecond, "Скорость в битах"),
                    (Unit::Milliseconds, "Задержка"),
                    (Unit::Cycles, "Такты"),
                ];
                let current = types
                    .iter()
                    .find(|(u, _)| Some(*u) == *unit)
                    .map_or("Все величины", |(_, l)| *l);
                let units = egui::ComboBox::from_id_salt(("sensor-units", &r.key))
                    .selected_text(current)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(unit, None, tr("Все величины"));
                        for (u, name) in types {
                            if Some(u) == *unit || sensors.iter().any(|s| s.series.unit == u) {
                                ui.selectable_value(unit, Some(u), name);
                            }
                        }
                    })
                    .response;
                ui.ctx().accesskit_node_builder(units.id, |n| {
                    n.set_label("Физическая величина датчика")
                });
                if (unit.is_some() || !text.is_empty()) && ui.button("Сбросить").clicked() {
                    *unit = None;
                    text.clear();
                }
            });
            let q = text.trim().to_lowercase();
            rows.retain(|s| {
                unit.is_none_or(|u| s.series.unit == u)
                    && (q.is_empty() || {
                        let v = format!("{} {} {}", s.series.label, s.source, s.series.key)
                            .to_lowercase();
                        q.split_whitespace().all(|t| v.contains(t))
                    })
            });
        }
        let selected = self.curves.entry(r.key.clone()).or_default();
        if !rows.iter().any(|m| m.series.key == *selected)
            && let Some(s) = rows
                .iter()
                .find(|s| s.series.value.is_some())
                .or(rows.first())
        {
            selected.clone_from(&s.series.key);
        }
        let current = rows.iter().copied().find(|m| &m.series.key == selected);
        let expert = workspace.mode == ExperienceMode::Expert;
        if let Some(m) = current {
            let series = &m.series;
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(series.unit.format(series.value))
                        .size(26.)
                        .strong(),
                );
                ui.label(tm_windows::i18n::translate(&series.label).into_owned());
                if expert {
                    let on_dash = workspace.has_dashboard_metric(snapshot, &r.key, &series.key);
                    let dash_label = if on_dash {
                        tr("✓ На Сводке")
                    } else {
                        tr("На Сводку")
                    };
                    if ui
                        .selectable_label(on_dash, dash_label)
                        .on_hover_text(tr("Закрепить или убрать датчик на главной Сводке"))
                        .clicked()
                    {
                        workspace.toggle_dashboard_metric(
                            snapshot,
                            &r.key,
                            &series.key,
                            &series.label,
                            TileStyle::Chart,
                        );
                    }
                    let on_overview = workspace.has_overview_pin(&r.key, &series.key);
                    let ov_label = if on_overview {
                        tr("✓ В Обзоре")
                    } else {
                        tr("В Обзор")
                    };
                    if ui
                        .selectable_label(on_overview, ov_label)
                        .on_hover_text(tr(
                            "Закрепить или убрать датчик на вкладке Обзор этого устройства",
                        ))
                        .clicked()
                    {
                        workspace.toggle_overview_pin(&r.key, &series.key);
                    }
                }
            });
            chart_for(h, r, &[series], at, span, Theme::for_ui(r.kind, ui), grid).show(ui, 106.);
            if let Some((n, values)) = h
                .get(&r.key)
                .and_then(|h| h.get(&series.key))
                .and_then(|points| window_stats(points, at, span))
            {
                let [min, mean, max] = values.map(|v| series.unit.format(Some(v)));
                ui.weak(fmt_tr(
                    "За {0} с · мин. {1} · сред. {2} · макс. {3} · замеров: {4}",
                    &[
                        span.to_string(),
                        min.clone(),
                        mean.clone(),
                        max.clone(),
                        n.to_string(),
                    ],
                ));
            }
        } else if rows.is_empty() {
            ui.weak(if sensors.is_empty() {
                "Нет доступных каналов для графика."
            } else {
                "Нет датчиков по выбранным условиям."
            });
        } else if !selected.is_empty() {
            ui.weak(tr(
                "Для выбранного графика нет свежего замера. Можно выбрать другой датчик.",
            ));
        }
        ui.add_space(4.);
        let compact = ui.available_width() < 360.;
        let show_pins = expert && !compact && ui.available_width() >= 520.;
        let cols = if compact {
            2
        } else if show_pins {
            4
        } else {
            3
        };
        egui::Grid::new(("sensor-channels", &r.key))
            .striped(true)
            .num_columns(cols)
            .max_col_width(
                ((ui.available_width() - ui.spacing().item_spacing.x * (cols - 1) as f32)
                    / cols as f32)
                    .max(35.),
            )
            .show(ui, |ui| {
                for s in rows {
                    let m = &s.series;
                    if ui
                        .selectable_label(
                            *selected == m.key,
                            tm_windows::i18n::translate(&m.label).into_owned(),
                        )
                        .on_hover_text(s.source)
                        .clicked()
                    {
                        selected.clone_from(&m.key);
                    }
                    ui.label(m.unit.format(m.value));
                    if !compact {
                        ui.weak(s.source);
                    }
                    if show_pins {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            let on_dash = workspace.has_dashboard_metric(snapshot, &r.key, &m.key);
                            if ui
                                .selectable_label(
                                    on_dash,
                                    RichText::new(if on_dash {
                                        tr("✓ Сводка")
                                    } else {
                                        tr("Сводка")
                                    })
                                    .small(),
                                )
                                .on_hover_text(tr("Закрепить или убрать датчик на главной Сводке"))
                                .clicked()
                            {
                                workspace.toggle_dashboard_metric(
                                    snapshot,
                                    &r.key,
                                    &m.key,
                                    &m.label,
                                    TileStyle::Compact,
                                );
                            }
                            let on_ov = workspace.has_overview_pin(&r.key, &m.key);
                            if ui
                                .selectable_label(
                                    on_ov,
                                    RichText::new(if on_ov {
                                        tr("✓ Обзор")
                                    } else {
                                        tr("Обзор")
                                    })
                                    .small(),
                                )
                                .on_hover_text(tr(
                                    "Закрепить или убрать датчик на вкладке Обзор этого устройства",
                                ))
                                .clicked()
                            {
                                workspace.toggle_overview_pin(&r.key, &m.key);
                            }
                        });
                    }
                    ui.end_row();
                }
            });
        if compact && let Some(s) = current {
            ui.weak(fmt_tr("Источник: {0}", &[s.source.to_string()]));
        }
        let has = |prefix: &str| {
            sensors.iter().any(|s| {
                s.series.value.is_some_and(f64::is_finite)
                    && s.series.key.starts_with("cpu-")
                    && s.series.key.contains(prefix)
            })
        };
        let mut missing = Vec::new();
        if r.kind == Kind::Gpu {
            for (key, label) in [
                ("gpu-power", "мощность платы"),
                ("gpu-temp", "температура GPU"),
                ("gpu-hotspot", "hotspot"),
                ("gpu-vram-temp", "температура VRAM"),
                ("gpu-core-v", "напряжение ядра"),
            ] {
                if r.diagnostics.get(key).is_none() {
                    missing.push(label);
                }
            }
            if !r.diagnostics.known_integrated_gpu()
                && !sensors.iter().any(|s| {
                    s.series.value.is_some_and(f64::is_finite)
                        && (s.series.key.starts_with("rail-input-")
                            || s.series.key.starts_with("rail-connector-pin-"))
                        && s.series.unit == tm_windows::performance::Unit::Volts
                })
            {
                missing.push(tr("напряжение разъёма питания"));
            }
        } else {
            if !has("-power") {
                missing.push(tr("мощность CPU"));
            }
            if !has("-temp") && !has("-tdie") {
                missing.push(tr("температура пакета"));
            }
            if !has("ccd") && r.model.to_ascii_lowercase().contains("amd") {
                missing.push(tr("температуры отдельных CCD"));
            }
        }
        if !missing.is_empty() {
            ui.separator();
            ui.label(fmt_tr(
                "Нет показаний: {0}.",
                &[missing
                    .iter()
                    .map(|m| tr(*m).to_string())
                    .collect::<Vec<_>>()
                    .join(", ")],
            ));
            ui.weak(if r.kind==Kind::Gpu{tr("Набор каналов зависит от платы и драйвера. Вход 12 В показывается только по датчику разъёма.")}
                else{tr("Показаны только те каналы, для которых получен замер процессора.")});
        }
        if !r.diagnostics.gpu_thermal_note.is_empty() && r.diagnostics.get("gpu-hotspot").is_none()
        {
            ui.weak(r.diagnostics.gpu_thermal_note);
        }
        if !r.diagnostics.collector.is_empty() {
            ui.weak(r.diagnostics.collector);
        }
        ui.weak(fmt_tr(
            "Возраст снимка: {0} с",
            &[at.elapsed().as_secs().to_string()],
        ));
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs(1));
    }
}
fn attr_name(id: u8) -> &'static str {
    match id {
        1 => "Ошибки чтения",
        3 => "Раскрутка",
        4 => "Циклы запуска",
        5 => "Переназначенные сектора",
        9 => "Время работы",
        10 => "Повторные раскрутки",
        12 => "Включения",
        187 => "Неисправимые ошибки",
        188 => "Тайм-ауты команд",
        190 => "Температура или атрибут производителя",
        194 => "Температура",
        193 => "Парковки головок",
        196 => "События переназначения",
        197 => "Нестабильные сектора",
        198 => "Неисправимые сектора",
        199 => "Ошибки интерфейса CRC",
        _ => "Атрибут производителя",
    }
}
pub(super) fn smart_report(s: &Smart, temperatures: &DiskTemperatures) -> String {
    let mut lines = vec![s.source.into()];
    lines.push(
        match s.warning {
            Some(true) => "Есть предупреждение устройства",
            Some(false) => "Устройство не сообщает критических предупреждений",
            None => "Статус предупреждений неизвестен",
        }
        .into(),
    );
    lines.extend(disk_temperature::report(temperatures));
    lines.extend(s.values.iter().map(|(k, v)| format!("{k}\t{v}")));
    if !s.attributes.is_empty() {
        lines.push("ID\tТиповое название\tТекущее\tНаихудшее\tRAW (hex)".into());
    }
    lines.extend(s.attributes.iter().map(|a| {
        format!(
            "{:02X}\t{}\t{}\t{}\t{:012X}",
            a.id,
            attr_name(a.id),
            a.current,
            a.worst,
            a.raw
        )
    }));
    lines.join("\r\n")
}
pub(super) fn smart(
    ui: &mut Ui,
    r: &Resource,
    help: &mut super::help::Help,
    snapshot: &super::Snapshot,
) {
    ui.heading("Состояние накопителя");
    let Some(s) = &r.diagnostics.smart else {
        ui.label(r.diagnostics.smart_note.unwrap_or(
            "Ждём ответа накопителя. Если диск или контроллер не передаёт SMART, замера не будет.",
        ));
        ui.weak(tr(
            "Отсутствие журнала не означает, что диск исправен или неисправен.",
        ));
        ui.separator();
        disk_temperature::show(ui, r, help, snapshot);
        return;
    };
    ui.horizontal_wrapped(|ui| {
        match s.warning {
            Some(true) => {
                ui.colored_label(ui.visuals().warn_fg_color, "Есть предупреждение устройства")
            }
            Some(false) => ui.strong(tr("Устройство не сообщает критических предупреждений")),
            None => ui.label(tr("Статус предупреждений неизвестен")),
        };
        crate::appearance::copy_button(
            ui,
            ("copy-smart", &r.key),
            "Копировать SMART",
            || smart_report(s, &r.diagnostics.disk_temperatures),
        );
    });
    ui.weak(fmt_tr(
        "{0} · замер {1} с назад",
        &[
            s.source.to_string(),
            s.sampled.elapsed().as_secs().to_string(),
        ],
    ));
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_secs(1));
    ui.separator();
    disk_temperature::show(ui, r, help, snapshot);
    ui.separator();
    egui::Grid::new(("smart-values", &r.key))
        .striped(true)
        .num_columns(2)
        .max_col_width((ui.available_width() * 0.48).max(55.))
        .show(ui, |ui| {
            for (k, v) in &s.values {
                ui.label(k);
                ui.monospace(v);
                ui.end_row();
            }
        });
    if !s.attributes.is_empty() {
        ui.separator();
        ui.strong(tr("Атрибуты ATA"));
        ui.weak(tr("Названия типовые. Единицы RAW зависят от производителя; нормализованное значение не является процентом здоровья."));
        egui::ScrollArea::horizontal()
            .id_salt(("smart-raw", &r.key))
            .show(ui, |ui| {
                egui::Grid::new(("smart-attrs", &r.key))
                    .striped(true)
                    .show(ui, |ui| {
                        for name in ["ID", "Атрибут", "Текущее", "Худшее", "RAW (hex)"]
                        {
                            ui.strong(name);
                        }
                        ui.end_row();
                        for a in &s.attributes {
                            ui.monospace(format!("{:02X}", a.id));
                            ui.label(attr_name(a.id));
                            ui.label(a.current.to_string());
                            ui.label(a.worst.to_string());
                            ui.monospace(format!("{:012X}", a.raw));
                            ui.end_row();
                        }
                    })
            });
    }
}

#[cfg(test)]
mod sensor_tests {
    use super::*;
    #[test]
    fn frozen_window_counts_real_zero_but_not_gaps_old_or_future_values() {
        let at = Instant::now();
        let s = std::time::Duration::from_secs(1);
        let h = History::from([
            (at - 3 * s, Some(99.)),
            (at - 2 * s, Some(0.)),
            (at - s, None),
            (at - s, Some(f64::NAN)),
            (at, Some(40.)),
            (at + s, Some(100.)),
        ]);
        assert_eq!(window_stats(&h, at, 2), Some((2, [0., 20., 40.])));
        assert_eq!(window_stats(&h, at - 4 * s, 2), None);
    }
}
