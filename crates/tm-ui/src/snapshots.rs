mod model;
mod review;
mod table;
#[cfg(test)]
mod tests;

use eframe::egui::{self, RichText, Ui};
use model::{Capture, Filter, Pair, Sort};
use std::time::Instant;
use tm_core::ProcessKey;
use tm_fluent::{Palette, Tone};
use tm_windows::details::Record;
use windows_sys::Win32::Foundation::SYSTEMTIME;

pub enum Intent {
    Capture,
    Details(ProcessKey),
}
struct Visible {
    revision: u64,
    query: String,
    filter: Filter,
    sort: Sort,
    indices: Vec<usize>,
    max_delta: u128,
}
#[derive(Default)]
pub struct Workbench {
    review: review::Review,
    pair: Pair,
    filter: Filter,
    sort: Sort,
    visible: Option<Visible>,
    selected: Option<ProcessKey>,
}
impl Workbench {
    pub fn capture(&mut self, ctx: &egui::Context, send: impl FnOnce() -> bool) {
        if self.pair.request(Instant::now()) {
            if !send() {
                self.pair.fail("Фоновый сборщик недоступен.");
            }
            ctx.request_repaint();
        }
    }
    pub fn schedule_timeout(&mut self, ctx: &egui::Context) {
        if let Some(delay) = self.pair.time_left(Instant::now()) {
            ctx.request_repaint_after(delay);
        }
    }
    pub fn receive(&mut self, at: Instant, clock: SYSTEMTIME, records: Result<&[Record], &str>) {
        self.pair.accept(
            at,
            || {
                format!(
                    "{:02}.{:02}.{} {:02}:{:02}:{:02}",
                    clock.wDay,
                    clock.wMonth,
                    clock.wYear,
                    clock.wHour,
                    clock.wMinute,
                    clock.wSecond
                )
            },
            records,
        );
    }
    pub fn show(&mut self, ui: &mut Ui, query: &mut String, records: &[Record]) -> Option<Intent> {
        crate::appearance::short_page(ui, "compare-short", 445., |ui| {
            self.page(ui, query, records)
        })
    }
    fn page(&mut self, ui: &mut Ui, query: &mut String, records: &[Record]) -> Option<Intent> {
        let mut intent = None;
        let p = Palette::get(ui.ctx());
        let next = if self.pair.a.is_none() {
            "Снять A"
        } else if self.pair.b.is_none() {
            "Снять B"
        } else {
            "Обновить B"
        };
        ui.horizontal_wrapped(|ui| {
            if tm_fluent::accent_button(ui, next, !self.pair.pending())
                .on_hover_text("Запросить новый снимок процессов (F5)")
                .clicked()
            {
                intent = Some(Intent::Capture);
            }
            if self.pair.pending() {
                tm_fluent::busy(ui, true);
                ui.label("Сбор снимка…");
                if ui.button("Отменить").clicked() {
                    self.pair.cancel();
                }
            } else if self.pair.a.is_some() {
                ui.menu_button("Действия", |ui| {
                    if ui
                        .add_enabled(
                            self.pair.b.is_some(),
                            egui::Button::new("Сделать B исходным"),
                        )
                        .clicked()
                    {
                        self.pair.promote();
                        self.selected = None;
                        ui.close();
                    }
                    if ui.button("Очистить снимки").clicked() {
                        self.pair.clear();
                        self.filter = Filter::All;
                        self.selected = None;
                        query.clear();
                        ui.close();
                    }
                });
            }
            if let (Some(a), Some(b)) = (&self.pair.a, &self.pair.b) {
                ui.label(format!(
                    "Между снимками: {}",
                    seconds(b.at.saturating_duration_since(a.at).as_secs_f64())
                ));
            }
        });
        if let Some(reason) = &self.pair.error {
            tm_fluent::notice(
                ui,
                Tone::Error,
                "Снимок не получен",
                reason,
                |ui| {
                    if ui.button("Повторить").clicked() {
                        intent = Some(Intent::Capture);
                    }
                },
            );
        }
        ui.add_space(5.);
        let wide = ui.available_width() >= 575.;
        egui::Frame::new()
            .fill(p.chrome)
            .stroke(egui::Stroke::new(1.0_f32, p.border))
            .corner_radius(6)
            .inner_margin(egui::Margin::symmetric(11, 7))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let stamp = |ui: &mut Ui, point: &str, label: &str, capture: Option<&Capture>| {
                    if wide {
                        ui.label(tm_fluent::section(ui, &format!("{point}  ·  {label}"), 15.));
                        ui.label(if let Some(c) = capture {
                            format!("{}   ·   Процессов: {}", c.clock, c.count())
                        } else {
                            "Ещё не снят".into()
                        });
                    } else {
                        ui.label(if let Some(c) = capture {
                            format!("{point}  ·  {}  ·  {} проц.", c.clock, c.count())
                        } else {
                            format!("{point}  ·  {label}: ещё не снят")
                        });
                    }
                };
                if wide {
                    ui.columns(2, |cols| {
                        stamp(&mut cols[0], "A", "Исходный", self.pair.a.as_ref());
                        stamp(&mut cols[1], "B", "Для сравнения", self.pair.b.as_ref());
                    });
                } else {
                    stamp(ui, "A", "Исходный", self.pair.a.as_ref());
                    stamp(ui, "B", "Для сравнения", self.pair.b.as_ref());
                }
            });
        ui.add_space(5.);
        if self.pair.b.is_none() {
            let (title, body) = if self.pair.a.is_none() {
                (
                    "Что изменилось между двумя замерами?",
                    "Снимите A, запустите интересующую задачу и вернитесь за снимком B. Диспетчер сравнит экземпляры процессов, память и время ЦП.",
                )
            } else {
                (
                    "Исходный снимок готов",
                    "Когда будете готовы, нажмите «Снять B» или F5. Можно сменить раздел или работать на паузе — снимок A останется здесь.",
                )
            };
            ui.label(tm_fluent::section(ui, title, 18.));
            ui.add(egui::Label::new(body).wrap());
            ui.weak("Снимки хранятся до закрытия диспетчера.");
            return intent;
        }
        let diff = &self.pair.diff;
        ui.horizontal_wrapped(|ui| {
            if wide {
                for f in Filter::ALL {
                    tm_fluent::tab(ui, &mut self.filter, f, f.label());
                }
            } else {
                egui::ComboBox::from_id_salt("snapshot-filter")
                    .selected_text(self.filter.label())
                    .show_ui(ui, |ui| {
                        for f in Filter::ALL {
                            ui.selectable_value(&mut self.filter, f, f.label());
                        }
                    })
                    .response
                    .widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::WidgetType::ComboBox,
                            true,
                            format!("Фильтр: {}", self.filter.label()),
                        )
                    });
            }
            egui::ComboBox::from_id_salt("snapshot-sort")
                .selected_text(self.sort.label())
                .show_ui(ui, |ui| {
                    for s in Sort::ALL {
                        ui.selectable_value(&mut self.sort, s, s.label());
                    }
                })
                .response
                .widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::WidgetType::ComboBox,
                        true,
                        format!("Сортировка: {}", self.sort.label()),
                    )
                });
        });
        let changed = self.visible.as_ref().is_none_or(|v| {
            v.revision != self.pair.revision
                || v.filter != self.filter
                || v.sort != self.sort
                || &v.query != query
        });
        if changed {
            self.review.invalidate();
            let indices = diff.visible(query, self.filter, self.sort);
            if self
                .selected
                .is_some_and(|key| !indices.iter().any(|&i| diff.rows[i].key == key))
            {
                self.selected = None;
            }
            let max_delta = indices
                .iter()
                .filter_map(|&i| diff.rows[i].delta())
                .map(i128::unsigned_abs)
                .max()
                .unwrap_or(0);
            self.visible = Some(Visible {
                revision: self.pair.revision,
                query: query.clone(),
                filter: self.filter,
                sort: self.sort,
                indices,
                max_delta,
            });
        }
        let indices = &self.visible.as_ref().unwrap().indices;
        if ui
            .button("Анализ показаний A/B…")
            .on_hover_text("Сравнить выбранный счётчик для отфильтрованных экземпляров")
            .clicked()
        {
            self.review.open = true;
        }
        self.review.show(ui.ctx(), diff, indices);
        ui.horizontal_wrapped(|ui|{
            ui.small(format!("В обоих: {}   ·   Только B: {}   ·   Только A: {}",diff.both,diff.only_b,diff.only_a));
            if diff.uncertain>0{ui.small(format!("Не сопоставлено PID: {}",diff.uncertain)).on_hover_text("Хотя бы в одном снимке Windows не сообщила однозначное время создания для этого PID. Он исключён из результатов.");}
        });
        if indices.is_empty() {
            tm_fluent::notice(
                ui,
                Tone::Info,
                "Нет подходящих строк",
                if diff.rows.is_empty() {
                    "Нет экземпляров с подтверждённой идентичностью."
                } else {
                    "Попробуйте другой фильтр или запрос."
                },
                |ui| {
                    if (!query.is_empty() || self.filter != Filter::All)
                        && ui.button("Сбросить поиск и фильтр").clicked()
                    {
                        query.clear();
                        self.filter = Filter::All;
                    }
                },
            );
            return intent;
        }
        ui.horizontal_wrapped(|ui| {
            crate::appearance::copy_button(ui, "snapshot-copy", "Копировать TSV", || {
                diff.tsv(indices)
            });
            ui.small(format!("Строк: {}", indices.len()));
        });
        let selected = self
            .selected
            .and_then(|key| diff.rows.iter().find(|r| r.key == key));
        let live = selected.is_some_and(|r| records.iter().any(|p| p.key == r.key));
        let footer_height = if wide { 58. } else { 80. };
        egui::TopBottomPanel::bottom("snapshot-reading")
            .exact_height(footer_height)
            .show_separator_line(false)
            .frame(
                egui::Frame::new()
                    .fill(p.chrome)
                    .inner_margin(egui::Margin::symmetric(9, 4)),
            )
            .show_inside(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add_enabled(live, egui::Button::new("В сведения"))
                            .on_disabled_hover_text(
                                "Выберите экземпляр, который есть в текущем списке процессов.",
                            )
                            .clicked()
                            && let Some(r) = selected
                        {
                            intent = Some(Intent::Details(r.key));
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            let label = selected.map_or_else(
                                || "Выберите строку".into(),
                                |r| format!("{} · PID {}", r.exe, r.key.pid),
                            );
                            ui.add(egui::Label::new(RichText::new(&label).strong()).truncate())
                                .on_hover_text(label);
                        });
                    });
                });
                if let Some(r) = selected {
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!(
                                "ОЗУ: {} → {}   ·   Время ЦП: {}{}",
                                bytes(r.before),
                                bytes(r.after),
                                cpu(r.ticks),
                                if live {
                                    ""
                                } else {
                                    "   ·   Нет в текущем списке"
                                }
                            ))
                            .small(),
                        )
                        .wrap(),
                    );
                } else {
                    ui.small("Здесь появятся показания A и B. Enter откроет сведения о процессе.");
                }
            });
        let enter = table::show(
            ui,
            diff,
            indices,
            &mut self.selected,
            changed,
            self.visible.as_ref().unwrap().max_delta,
        );
        if let Some(key) = enter
            && records.iter().any(|r| r.key == key)
        {
            intent = Some(Intent::Details(key));
        }
        intent
    }
}
fn bytes(v: Option<u64>) -> String {
    tm_windows::performance::Unit::Bytes.format(v.map(|n| n as f64))
}
fn signed(v: Option<i128>) -> String {
    match v {
        None => "—".into(),
        Some(0) => bytes(Some(0)),
        Some(n) => format!(
            "{}{}",
            if n > 0 { "+" } else { "−" },
            bytes(Some(n.unsigned_abs() as u64))
        ),
    }
}
fn seconds(v: f64) -> String {
    format!("{v:.2} с").replace('.', ",")
}
fn cpu(ticks: Option<u64>) -> String {
    ticks.map_or_else(
        || "—".into(),
        |n| {
            if n > 0 && n < 100_000 {
                "< 0,01 с".into()
            } else {
                seconds(n as f64 / 10_000_000.)
            }
        },
    )
}
