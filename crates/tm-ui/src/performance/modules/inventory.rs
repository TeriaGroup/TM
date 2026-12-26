use super::{Modules, board, property_grid, slot_label, undescribed};
use eframe::egui::{self, RichText, Ui};
use tm_windows::i18n::{fmt_tr, tr};
use tm_windows::performance::{Resource, memory::Dimm};

type Row = (&'static str, String);

fn module_fields(d: &Dimm) -> Vec<Row> {
    if d.empty {
        return vec![("Слот", d.slot()), ("Состояние", "Пусто".into())];
    }
    let text = |s: &str| if s.is_empty() { "—".into() } else { s.into() };
    vec![
        ("Слот", d.slot()),
        ("Состояние", "Установлен модуль".into()),
        ("Производитель", text(&d.maker)),
        ("Артикул", text(&d.part)),
        ("Серийный номер", text(&d.serial)),
        (
            "Ёмкость",
            d.capacity
                .map_or_else(|| "—".into(), |n| crate::management::format_bytes(n as f64)),
        ),
        ("Тип памяти", text(d.kind.unwrap_or(""))),
        ("Форм-фактор", text(d.form.unwrap_or(""))),
    ]
}
fn mode_fields(d: &Dimm) -> Vec<Row> {
    if d.empty {
        return vec![];
    }
    let unknown = || "—".into();
    let speed = |v: Option<u32>| v.map_or_else(unknown, |v| format!("{v} МТ/с"));
    let bits = |v: Option<u16>| v.map_or_else(unknown, |v| format!("{v} бит"));
    let volts = |v: Option<u16>| {
        v.map_or_else(unknown, |v| {
            format!("{:.3} В", f64::from(v) / 1000.).replace('.', ",")
        })
    };
    vec![
        ("Настроенная скорость", speed(d.configured)),
        (
            "Частота по настройке DDR",
            d.configured
                .filter(|_| matches!(d.kind, Some("DDR" | "DDR2" | "DDR3" | "DDR4" | "DDR5")))
                .map_or_else(unknown, |v| {
                    format!("{} МГц", (f64::from(v) / 2.).to_string().replace('.', ","))
                }),
        ),
        ("Паспортная скорость SMBIOS", speed(d.rated)),
        ("Настроенное напряжение", volts(d.voltage[2])),
        ("Минимальное напряжение", volts(d.voltage[0])),
        ("Максимальное напряжение", volts(d.voltage[1])),
        ("Ширина данных", bits(d.data_bits)),
        ("Суммарная ширина", bits(d.total_bits)),
        ("Ранги", d.ranks.map_or_else(unknown, |v| v.to_string())),
    ]
}
pub(super) fn fields(d: &Dimm) -> impl Iterator<Item = Row> {
    module_fields(d).into_iter().chain(mode_fields(d))
}

fn summary(ui: &mut Ui, r: &Resource) {
    let all = &r.diagnostics.modules;
    let mut installed = all.iter().filter(|d| !d.empty);
    let occupied = installed.clone().count();
    let capacity = installed.try_fold(0u64, |sum, d| sum.checked_add(d.capacity?));
    let partial = r.diagnostics.undescribed_slots != 0;
    ui.horizontal_wrapped(|ui| {
        if let Some(bytes) = capacity.filter(|_| occupied > 0) {
            let name = if partial {
                "В описанных слотах"
            } else {
                "Установлено"
            };
            ui.label(tm_fluent::section(
                ui,
                &format!("{name}: {}", crate::management::format_bytes(bytes as f64)),
                15.,
            ));
        }
        ui.label(if partial {
            fmt_tr(
                "Описано слотов: {0}, занято: {1}",
                &[all.len().to_string(), occupied.to_string()],
            )
        } else {
            fmt_tr(
                "Занято слотов: {0} из {1}",
                &[occupied.to_string(), all.len().to_string()],
            )
        });
    });
    if let Some(note) = undescribed(r) {
        ui.weak(note);
    }
    ui.label(
        RichText::new("Порядок слотов по SMBIOS. Расположение на схеме условное.")
            .small()
            .weak(),
    );
}

fn properties(ui: &mut Ui, d: &Dimm) {
    let module = |ui: &mut Ui| {
        ui.label(tm_fluent::section(ui, tr("Модуль"), 15.));
        property_grid(ui, "dimm-identity", false, module_fields(d));
    };
    let mode = |ui: &mut Ui| {
        ui.label(tm_fluent::section(ui, tr("Режим по SMBIOS"), 15.));
        property_grid(ui, "dimm-mode", false, mode_fields(d));
        ui.label(
            RichText::new(
                "Частота рассчитана из скорости DDR (МТ/с ÷ 2). Напряжение указано прошивкой.",
            )
            .small()
            .weak(),
        );
    };
    if ui.available_width() >= ui.text_style_height(&egui::TextStyle::Body) * 38. {
        ui.columns(2, |cols| {
            module(&mut cols[0]);
            mode(&mut cols[1]);
        });
    } else {
        module(ui);
        ui.add_space(6.);
        mode(ui);
    }
}

fn selector(ui: &mut Ui, all: &[Dimm], idx: &mut usize) {
    let choose = |ui: &mut Ui| {
        let label = ui.label(tr("Выбранный слот"));
        let width = ui.available_width().clamp(1., 310.);
        egui::ComboBox::from_id_salt("chosen-dimm")
            .width(width)
            .truncate()
            .selected_text(format!("{} · {}", *idx + 1, all[*idx].slot()))
            .show_ui(ui, |ui| {
                ui.set_max_width(width);
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                for (i, d) in all.iter().enumerate() {
                    ui.selectable_value(idx, i, format!("{} · {}", i + 1, slot_label(d)));
                }
            })
            .response
            .labelled_by(label.id);
    };
    if ui.available_width() < 280. {
        ui.vertical(choose);
    } else {
        ui.horizontal(choose);
    }
}

impl Modules {
    pub(super) fn inventory<'r>(&mut self, ui: &mut Ui, r: &'r Resource) -> Option<&'r Dimm> {
        let all = &r.diagnostics.modules;
        ui.horizontal_wrapped(|ui| {
            ui.heading(tr("Модули памяти"));
            if !all.is_empty() || !r.diagnostics.sensors.is_empty() || !r.diagnostics.spd.is_empty()
            {
                crate::appearance::copy_button(
                    ui,
                    "dimm-copy",
                    if all.is_empty() {
                        "Копировать показания"
                    } else {
                        "Копировать слоты"
                    },
                    || self.report(r),
                );
            }
        });
        let Some(mut idx) = self.selected_index(all) else {
            ui.label(tr("В SMBIOS нет описания слотов памяти."));
            if let Some(note) = undescribed(r) {
                ui.weak(note);
            }
            return None;
        };
        summary(ui, r);
        ui.add_space(3.);
        if let Some(next) = board::show(ui, all, idx) {
            idx = next;
        }
        ui.add_space(4.);
        selector(ui, all, &mut idx);
        let d = &all[idx];
        self.selected = Some(d.handle);
        ui.add_space(3.);
        ui.separator();
        if d.empty {
            ui.label(tm_fluent::section(ui, tr("Свободный слот"), 18.));
            ui.label(fmt_tr(
                "{0}: по данным SMBIOS модуль не установлен.",
                &[d.slot().to_string()],
            ));
        } else {
            let title = [d.maker.as_str(), d.part.as_str()]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            let title = if title.is_empty() {
                fmt_tr("Модуль в слоте {0}", &[(idx + 1).to_string()])
            } else {
                title
            };
            ui.add(
                egui::Label::new(tm_fluent::section(ui, &title, 18.))
                    .wrap()
                    .selectable(true),
            );
            ui.add_space(3.);
            properties(ui, d);
        }
        Some(d)
    }
}
