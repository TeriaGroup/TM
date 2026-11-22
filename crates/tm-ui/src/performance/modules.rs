mod board;
mod inventory;
#[cfg(test)]
mod tests;
use eframe::egui::{self, Ui};
use std::{
    io::{self, Read},
    path::PathBuf,
    sync::mpsc::{Receiver, TryRecvError},
};
use tm_windows::performance::{
    Resource,
    memory::{
        Dimm,
        cpuz::{self, Report},
    },
};

type Imported = Result<Option<(String, Report)>, String>;
#[derive(Default)]
pub(super) struct Modules {
    selected: Option<u16>,
    picker: Option<Receiver<Imported>>,
    imported: Option<(String, Report)>,
    report_index: usize,
    spd_choice: Option<(String, String, String)>,
    error: Option<String>,
}
fn slot_label(d: &Dimm) -> String {
    let state = if d.empty {
        "Пусто".into()
    } else {
        d.capacity.map_or_else(
            || "Занят · ёмкость неизвестна".into(),
            |n| crate::management::format_bytes(n as f64),
        )
    };
    format!("{} · {state}", d.slot())
}
fn undescribed(r: &Resource) -> Option<String> {
    let n = r.diagnostics.undescribed_slots;
    (n > 0).then(|| format!("Позиций без описания: {n}. Прошивка не указала, заняты ли они."))
}
fn load(path: PathBuf) -> Imported {
    let file = std::fs::File::open(&path).map_err(|e| e.to_string())?;
    const MAX: usize = 8 * 1024 * 1024;
    let mut bytes = Vec::new();
    file.take(MAX as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > MAX {
        return Err("Отчёт больше 8 МиБ.".into());
    }
    let s = if let Some(b) = bytes.strip_prefix(&[0xff, 0xfe]) {
        let (words, tail) = b.as_chunks::<2>();
        if !tail.is_empty() {
            return Err("Неполная строка UTF-16 в отчёте.".into());
        }
        String::from_utf16_lossy(
            &words
                .iter()
                .map(|v| u16::from_le_bytes(*v))
                .collect::<Vec<_>>(),
        )
    } else {
        String::from_utf8_lossy(&bytes).into_owned()
    };
    Ok(Some((
        path.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        cpuz::parse(&s)?,
    )))
}
impl Modules {
    fn selected_index(&self, all: &[Dimm]) -> Option<usize> {
        all.iter()
            .position(|d| Some(d.handle) == self.selected)
            .or_else(|| all.iter().position(|d| !d.empty))
            .or_else(|| (!all.is_empty()).then_some(0))
    }
    fn spd_index(&self, spd: &[tm_windows::performance::memory::spd::Module]) -> usize {
        self.spd_choice
            .as_ref()
            .and_then(|(slot, part, serial)| {
                spd.iter()
                    .position(|s| s.slot == *slot && s.part == *part && s.serial == *serial)
            })
            .unwrap_or(0)
    }
    fn open(&mut self, ctx: egui::Context, path: Option<PathBuf>) {
        if self.picker.is_some() {
            return;
        }
        let owner =
            unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow() } as isize;
        let (tx, rx) = std::sync::mpsc::channel();
        match std::thread::Builder::new()
            .name("memory-report".into())
            .spawn(move || {
                let selected =
                    path.map_or_else(|| crate::dialogs::pick_cpuz(owner), |p| Ok(Some(p)));
                let result = match selected {
                    Ok(Some(p)) => load(p),
                    Ok(None) => Ok(None),
                    Err(e) => Err(e.to_string()),
                };
                let _ = tx.send(result);
                ctx.request_repaint();
            }) {
            Ok(_) => {
                self.picker = Some(rx);
                self.error = None;
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }
    fn poll(&mut self) {
        let Some(rx) = &self.picker else { return };
        let r = match rx.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => return,
            Err(_) => Err(io::Error::other("Чтение отчёта прервано.").to_string()),
        };
        self.picker = None;
        match r {
            Ok(Some(v)) => {
                self.imported = Some(v);
                self.report_index = 0;
                self.error = None;
            }
            Ok(None) => (),
            Err(e) => self.error = Some(e),
        }
    }
    pub fn report(&self, r: &Resource) -> String {
        let all = &r.diagnostics.modules;
        let selected = self.selected_index(all).map(|i| &all[i]);
        let mut out = Vec::new();
        if !all.is_empty() || r.diagnostics.undescribed_slots > 0 {
            out.push("Слоты памяти · SMBIOS".into());
            out.extend(all.iter().map(slot_label));
            out.extend(undescribed(r));
        }
        if let Some(d) = selected {
            out.push("Выбранный слот · SMBIOS".into());
            out.extend(inventory::fields(d).map(|(k, v)| format!("{k}\t{v}")));
            if d.empty {
                return out.join("\r\n");
            }
        }
        let matched = selected.and_then(|d| {
            r.diagnostics
                .spd
                .iter()
                .find(|m| m.matches(d, all, &r.diagnostics.spd))
        });
        let fallback = self.spd_index(&r.diagnostics.spd);
        if let Some(m) = matched.or_else(|| r.diagnostics.spd.get(fallback)) {
            if matched.is_none() {
                out.push(format!(
                    "Отдельно выбранная SPD: {} (привязка к слоту не подтверждена)",
                    m.slot
                ));
            }
            out.extend(
                m.rows
                    .iter()
                    .map(|(k, v)| format!("SPD · {}\t{k}\t{v}", m.slot)),
            );
        }
        out.extend(
            r.diagnostics
                .sensors
                .iter()
                .filter(|s| {
                    s.series.key.starts_with("timing-") || s.series.key.starts_with("bios-")
                })
                .map(|s| {
                    format!(
                        "{} · {}\t{}\t{}",
                        if s.series.key.starts_with("bios-") {
                            "Настройка UEFI"
                        } else {
                            "Режим контроллера"
                        },
                        s.series.label,
                        s.series.unit.format(s.series.value),
                        s.source
                    )
                }),
        );
        if let Some((filename, report)) = &self.imported {
            out.push(format!("CPU-Z · снимок: {filename}"));
            out.extend(
                report
                    .active
                    .iter()
                    .map(|(k, v)| format!("Контроллер\t{k}\t{v}")),
            );
            let matched = selected.and_then(|d| report.matching(d, all));
            if let Some(i) = matched
                .or_else(|| (self.report_index < report.modules.len()).then_some(self.report_index))
            {
                let m = &report.modules[i];
                if matched.is_none() {
                    out.push(format!("Отдельный модуль из отчёта: {}", m.slot));
                }
                out.extend(
                    m.settings
                        .iter()
                        .chain(&m.profiles)
                        .map(|(k, v)| format!("SPD · {}\t{k}\t{v}", m.slot)),
                );
            }
        }
        out.join("\r\n")
    }
    pub fn show(&mut self, ui: &mut Ui, r: &Resource) {
        self.poll();
        let all = &r.diagnostics.modules;
        if self.inventory(ui, r).is_some_and(|d| d.empty) {
            return;
        }
        ui.separator();
        ui.label(tm_fluent::section(ui, "Режим контроллера", 18.));
        let live: Vec<_> = r
            .diagnostics
            .sensors
            .iter()
            .filter(|s| s.series.key.starts_with("timing-"))
            .collect();
        if live.is_empty() {
            ui.label("Контроллер не сообщил действующие тайминги.");
        } else {
            ui.strong("Текущие тайминги · данные контроллера");
            grid(
                ui,
                "live-timings",
                live.iter().map(|s| {
                    (
                        s.series.label.as_str(),
                        s.series.unit.format(s.series.value),
                    )
                }),
            );
        }
        let bios: Vec<_> = r
            .diagnostics
            .sensors
            .iter()
            .filter(|s| s.series.key.starts_with("bios-"))
            .collect();
        if !bios.is_empty() {
            ui.strong("Настройки UEFI");
            ui.weak(
                "Значения, запрошенные прошивкой. Они могут отличаться от действующих таймингов.",
            );
            grid(
                ui,
                "bios-timings",
                bios.iter().map(|s| {
                    (
                        s.series.label.as_str(),
                        s.series.unit.format(s.series.value),
                    )
                }),
            );
        }
        if let Some(stamp) = r.diagnostics.firmware_at_ms
            && (!bios.is_empty() || !live.is_empty())
        {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            ui.weak(format!(
                "Прошивка опрошена {} с назад",
                now.saturating_sub(stamp / 1000)
            ));
        }
        ui.separator();
        ui.label(tm_fluent::section(ui, "Профили SPD", 18.));
        let spd = &r.diagnostics.spd;
        if spd.is_empty() {
            ui.label(if r.diagnostics.spd_state.is_empty() {
                "Ожидание данных модулей."
            } else {
                r.diagnostics.spd_state
            });
        } else {
            let attached = all
                .iter()
                .find(|d| Some(d.handle) == self.selected)
                .and_then(|d| spd.iter().position(|m| m.matches(d, all, spd)));
            let i = if let Some(i) = attached {
                ui.strong("SPD выбранной планки");
                i
            } else {
                let mut index = self.spd_index(spd);
                ui.weak("Однозначного совпадения с выбранным слотом нет. Выберите отдельно прочитанную микросхему SPD.");
                egui::ComboBox::from_id_salt("native-spd-module")
                    .width(ui.available_width().min(300.))
                    .truncate()
                    .selected_text(&spd[index].slot)
                    .show_ui(ui, |ui| {
                        for (i, m) in spd.iter().enumerate() {
                            ui.selectable_value(&mut index, i, format!("{} · {}", m.slot, m.part));
                        }
                    });
                let m = &spd[index];
                if self.spd_choice.as_ref().is_none_or(|(slot, part, serial)| {
                    *slot != m.slot || *part != m.part || *serial != m.serial
                }) {
                    self.spd_choice = Some((m.slot.clone(), m.part.clone(), m.serial.clone()));
                }
                index
            };
            let m = &spd[i];
            ui.label(format!(
                "{} · {} · {}",
                m.slot,
                m.part,
                if m.serial.is_empty() {
                    "без серийного номера"
                } else {
                    &m.serial
                }
            ));
            ui.weak("JEDEC описывает штатные возможности. XMP и EXPO — сохранённые профили; их наличие не означает, что профиль включён.");
            grid(
                ui,
                "native-spd",
                m.rows.iter().map(|(k, v)| (k.as_str(), v.clone())),
            );
        }
        if !r.diagnostics.collector.is_empty() {
            ui.weak(r.diagnostics.collector);
        }
        egui::CollapsingHeader::new("Сравнить с сохранённым TXT CPU-Z").show(ui,|ui|{
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    self.picker.is_none(),
                    egui::Button::new("Открыть TXT CPU-Z…"),
                )
                .clicked()
            {
                self.open(ui.ctx().clone(), None);
            }
            if self.picker.is_some() {
                ui.label("Открываем отчёт…");
            }
            if self.imported.is_some() && ui.small_button("Убрать отчёт").clicked() {
                self.imported = None;
                self.error = None;
            }
        });
        if let Some(path) = ui.input(|i| i.raw.dropped_files.iter().find_map(|f| f.path.clone())) {
            self.open(ui.ctx().clone(), Some(path));
        }
        if let Some(error) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        let Some((file, report)) = &self.imported else {
            return;
        };
        ui.strong(format!("Снимок: {file}"));
        ui.weak("Это данные на момент сохранения отчёта, а не текущий замер.");
        if !report.active.is_empty() {
            ui.label("Тайминги контроллера в отчёте");
            grid(
                ui,
                "imported-active",
                report.active.iter().map(|(k, v)| (k.as_str(), v.clone())),
            );
        }
        if report.modules.is_empty() {
            return;
        }
        let matched = all
            .iter()
            .find(|d| Some(d.handle) == self.selected)
            .and_then(|d| report.matching(d, all));
        let idx = if let Some(i) = matched {
            ui.strong(format!("SPD выбранной планки · {}", report.modules[i].slot));
            i
        } else {
            ui.weak("Однозначного совпадения с выбранной планкой нет. Ниже — отдельный модуль из файла.");
             egui::ComboBox::from_id_salt("report-dimm")
                .width(ui.available_width().min(300.)).truncate()
                .selected_text(&report.modules[self.report_index].slot)
                .show_ui(ui, |ui| {
                    for (i, d) in report.modules.iter().enumerate() {
                        ui.selectable_value(
                            &mut self.report_index,
                            i,
                            format!("{} · {}", d.slot, d.part),
                        );
                    }
                });
            self.report_index
        };
        let m = &report.modules[idx];
        if !m.settings.is_empty() {
            grid(
                ui,
                "imported-spd-settings",
                m.settings.iter().map(|(k, v)| (k.as_str(), v.clone())),
            );
        }
        if m.profiles.is_empty() {
            ui.label("Для этого модуля в отчёте нет таблиц SPD.");
        } else {
            ui.weak("CL–tRCD–tRP–tRAS, далее tRC/CR при наличии; после @ — частота DRAM. Профиль сам по себе не означает, что он включён.");
            grid(
                ui,
                "imported-spd",
                m.profiles.iter().map(|(k, v)| (k.as_str(), v.clone())),
            );
        }
        });
    }
}
fn grid<'a>(ui: &mut Ui, id: &str, rows: impl IntoIterator<Item = (&'a str, String)>) {
    property_grid(ui, id, true, rows);
}

fn property_grid<'a>(
    ui: &mut Ui,
    id: &str,
    striped: bool,
    rows: impl IntoIterator<Item = (&'a str, String)>,
) {
    let column = ((ui.available_width() - 12.) * 0.5).max(1.);
    egui::Grid::new(id)
        .num_columns(2)
        .striped(striped)
        .min_col_width(column.min(116.))
        .max_col_width(column)
        .spacing([12., 4.])
        .show(ui, |ui| {
            for (label, v) in rows {
                ui.add(egui::Label::new(egui::RichText::new(label).weak()).wrap());
                ui.add(egui::Label::new(v).wrap().selectable(true));
                ui.end_row();
            }
        });
}
