use eframe::egui::{self, Sense, Ui};
use egui_extras::{Column, TableBuilder};
use std::cmp::Ordering;
#[cfg(test)]
mod tests;
mod widths;
use widths::Widths;
pub(super) const HEADER_HEIGHT: f32 = 35.0;

pub struct Cell {
    pub text: String,
    number: Option<f64>,
    missing: Option<&'static str>,
    status: Option<(bool, bool, &'static str)>,
    numeric: bool,
}

impl Cell {
    pub fn text(s: impl Into<String>) -> Self {
        Self {
            text: s.into(),
            number: None,
            missing: None,
            status: None,
            numeric: false,
        }
    }
    pub fn metric(v: Option<f64>, f: impl FnOnce(f64) -> String) -> Self {
        let v = v.filter(|v| v.is_finite());
        Self {
            text: v.map(f).unwrap_or_else(|| "—".into()),
            number: v,
            missing: v.is_none().then_some("Нет показания."),
            status: None,
            numeric: true,
        }
    }
    pub fn ranked(v: f64, title: &str) -> Self {
        Self {
            number: Some(v),
            ..Self::text(title)
        }
    }
    pub fn subtotal(
        values: impl Iterator<Item = Option<f64>>,
        format: impl FnOnce(f64) -> String,
    ) -> Self {
        let mut missing = false;
        let sum = values
            .inspect(|v| missing |= v.is_none())
            .flatten()
            .reduce(|a, b| a + b);
        let mut cell = Self::metric(sum, format);
        if missing && sum.is_some() {
            cell.text.push('*');
        }
        cell
    }
    pub fn unavailable(reason: &'static str) -> Self {
        Self {
            text: "—".into(),
            number: None,
            missing: Some(reason),
            status: None,
            numeric: false,
        }
    }
    pub fn state(text: &str, on: bool, can_change: bool, hint: &'static str) -> Self {
        Self {
            status: Some((on, can_change, hint)),
            ..Self::text(text)
        }
    }
    fn cmp(&self, rhs: &Self, desc: bool) -> Ordering {
        match (self.missing.is_some(), rhs.missing.is_some()) {
            (true, false) => return Ordering::Greater,
            (false, true) => return Ordering::Less,
            _ => {}
        }
        let result = match (self.number, rhs.number) {
            (Some(a), Some(b)) => a.total_cmp(&b),
            (Some(_), None) => return Ordering::Less,
            (None, Some(_)) => return Ordering::Greater,
            (None, None) => self.text.to_lowercase().cmp(&rhs.text.to_lowercase()),
        };
        if desc { result.reverse() } else { result }
    }
}

pub struct Row<K> {
    pub key: K,
    pub cells: Vec<Cell>,
}
#[derive(Clone, Copy, Default, PartialEq)]
pub struct Sort {
    pub column: usize,
    pub descending: bool,
}

pub fn draw<K: PartialEq + Clone + Send + Sync + 'static>(
    ui: &mut Ui,
    id: &'static str,
    headers: &[(&str, f32)],
    mut rows: Vec<Row<K>>,
    sort: &mut Sort,
    selected: Option<&K>,
    height: f32,
) -> Option<K> {
    sort_rows(&mut rows, *sort);
    draw_sorted(ui, id, headers, &rows, sort, selected, height)
}

pub fn sort_rows<K>(rows: &mut [Row<K>], sort: Sort) {
    if rows.len() < 2 {
        return;
    }
    if rows.iter().all(|r| r.cells[sort.column].number.is_none()) {
        let key = |r: &Row<K>| {
            let c = &r.cells[sort.column];
            c.missing.is_none().then(|| c.text.to_lowercase())
        };
        if sort.descending {
            rows.sort_by_cached_key(|r| std::cmp::Reverse(key(r)));
        } else {
            rows.sort_by_cached_key(|r| {
                let s = key(r);
                (s.is_none(), s)
            });
        }
        return;
    }
    rows.sort_by(|a, b| a.cells[sort.column].cmp(&b.cells[sort.column], sort.descending));
}

pub fn draw_sorted<K: PartialEq + Clone + Send + Sync + 'static>(
    ui: &mut Ui,
    id: &'static str,
    headers: &[(&str, f32)],
    rows: &[Row<K>],
    sort: &mut Sort,
    selected: Option<&K>,
    height: f32,
) -> Option<K> {
    draw_interactive(ui, id, headers, rows, sort, selected, height, None).0
}
pub(super) struct ContextMenu<'a, K> {
    pub identity: fn(&K) -> egui::Id,
    pub show: &'a mut dyn FnMut(&mut Ui, &K),
}
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_interactive<K: PartialEq + Clone + Send + Sync + 'static>(
    ui: &mut Ui,
    id: &'static str,
    headers: &[(&str, f32)],
    rows: &[Row<K>],
    sort: &mut Sort,
    selected: Option<&K>,
    height: f32,
    mut menu: Option<ContextMenu<'_, K>>,
) -> (Option<K>, Option<K>) {
    let mut clicked = None;
    let mut toggled = None;
    let mut sort_clicked = None;
    let table_id = ui.make_persistent_id(id);
    let pressed_id = table_id.with("pointer-origin");
    if ui.input(|i| i.pointer.any_pressed()) {
        ui.data_mut(|d| d.remove::<K>(pressed_id));
    }
    let focus_id = table_id.with("rows");
    let height = height.min(ui.available_height()).max(0.);
    let body_height = (height - HEADER_HEIGHT).max(0.);
    let area = egui::Rect::from_min_size(
        ui.next_widget_position(),
        egui::vec2(ui.available_width(), height),
    );
    let focus = ui.interact(area, focus_id, Sense::focusable_noninteractive());
    focus.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Other,
            true,
            "Список. Стрелки выбирают строку, Home и End переходят к краям.",
        )
    });
    let mut scroll = None;
    if focus.has_focus()
        && !rows.is_empty()
        && !egui::Popup::is_any_open(ui.ctx())
        && ui.memory(|m| m.top_modal_layer().is_none())
    {
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                focus_id,
                egui::EventFilter {
                    vertical_arrows: true,
                    ..Default::default()
                },
            )
        });
        let index = selected.and_then(|k| rows.iter().position(|r| &r.key == k));
        if menu.is_none()
            && let Some(n) = index
            && crate::appearance::take_copy(ui.ctx())
        {
            ui.ctx().copy_text(
                rows[n]
                    .cells
                    .iter()
                    .map(|c| c.text.replace(['\t', '\n', '\r'], " "))
                    .collect::<Vec<_>>()
                    .join("\t"),
            );
        }
        let step = (body_height / crate::appearance::row_height(ui))
            .floor()
            .max(1.) as usize;
        ui.input_mut(|i| {
            use egui::{Key, Modifiers};
            let last = rows.len() - 1;
            for (key, n) in [
                (
                    Key::ArrowDown,
                    index.map_or(0, |v| v.saturating_add(1).min(last)),
                ),
                (Key::ArrowUp, index.map_or(last, |i| i.saturating_sub(1))),
                (Key::Home, 0),
                (Key::End, last),
                (
                    Key::PageDown,
                    index.unwrap_or(0).saturating_add(step).min(last),
                ),
                (Key::PageUp, index.unwrap_or(0).saturating_sub(step)),
            ] {
                if i.consume_key(Modifiers::NONE, key) {
                    scroll = Some(n);
                    clicked = Some(rows[n].key.clone());
                    break;
                }
            }
        });
    }
    let line = crate::appearance::row_height(ui);
    let mut widths = Widths::load(ui, table_id.with("widths"), headers);
    let scroll_source = crate::appearance::table_scroll_source(ui);
    let palette = tm_fluent::Palette::get(ui.ctx());
    egui::ScrollArea::horizontal()
        .id_salt((id, "horizontal"))
        .scroll_source(scroll_source)
        .show(ui, |ui| {
            ui.set_width(widths.canvas);
            ui.spacing_mut().item_spacing = egui::vec2(1.0, 0.0);
            let divider = palette.border;
            let mut table = TableBuilder::new(ui)
                .id_salt(id)
                .striped(false)
                .resizable(false)
                .drag_to_scroll(scroll_source.drag)
                .max_scroll_height(body_height)
                .min_scrolled_height(body_height.min(45.))
                .sense(Sense::click())
                .cell_layout(egui::Layout::left_to_right(egui::Align::Center));
            if let Some(n) = scroll {
                table = table.scroll_to_row(n, None);
            }
            for i in 0..headers.len() {
                table = table.column(Column::exact(widths.get(i)).clip(true));
            }
            table
                .header(HEADER_HEIGHT, |mut row| {
                    for (i, (label, _)) in headers.iter().enumerate() {
                        row.col(|ui| {
                            let rect = ui.max_rect();
                            ui.painter().hline(
                                rect.x_range(),
                                rect.bottom() - 0.5,
                                egui::Stroke::new(1.0_f32, divider),
                            );
                            ui.painter().vline(
                                rect.right() - 0.5,
                                rect.y_range(),
                                egui::Stroke::new(1.0_f32, divider),
                            );
                            let has_grip = i + 1 < headers.len();
                            let right = rect.right() - if has_grip { 7.0 } else { 0.0 };
                            let button = egui::Rect::from_min_max(
                                rect.min,
                                egui::pos2(right, rect.bottom()),
                            );
                            let response =
                                ui.interact(button, table_id.with(("heading", i)), Sense::click());
                            response.widget_info(|| {
                                egui::WidgetInfo::labeled(
                                    egui::WidgetType::Button,
                                    ui.is_enabled(),
                                    format!(
                                        "{}{}",
                                        label,
                                        if sort.column != i {
                                            ""
                                        } else if sort.descending {
                                            " · по убыванию"
                                        } else {
                                            " · по возрастанию"
                                        }
                                    ),
                                )
                            });
                            let hot = response.hovered() || response.has_focus();
                            let ink = if hot { palette.on_control } else { palette.ink };
                            if hot {
                                ui.painter().rect_filled(
                                    button.shrink(1.0),
                                    3.0,
                                    ui.visuals().widgets.hovered.weak_bg_fill,
                                );
                            }
                            if response.has_focus() {
                                ui.painter().rect_stroke(
                                    button.shrink(1.),
                                    3,
                                    if palette.contrast {
                                        egui::Stroke::new(2.0_f32, ink)
                                    } else {
                                        ui.visuals().selection.stroke
                                    },
                                    egui::StrokeKind::Inside,
                                );
                            }
                            let text_width =
                                button.width() - if i == sort.column { 28.0 } else { 15.0 };
                            let galley = egui::WidgetText::from(*label).into_galley(
                                ui,
                                Some(egui::TextWrapMode::Truncate),
                                text_width.max(1.0),
                                egui::TextStyle::Body,
                            );
                            let elided = galley.elided;
                            let pos = egui::pos2(
                                rect.left() + 8.0,
                                rect.center().y - galley.size().y / 2.0,
                            );
                            ui.painter().galley(pos, galley, ink);
                            if i == sort.column {
                                let c = egui::pos2(right - 8.0, rect.center().y);
                                let delta = if sort.descending { -1.8 } else { 1.8 };
                                ui.painter().add(egui::Shape::line(
                                    vec![
                                        c + egui::vec2(-3.4, delta),
                                        c - egui::vec2(0.0, delta),
                                        c + egui::vec2(3.4, delta),
                                    ],
                                    egui::Stroke::new(1.35_f32, ink),
                                ));
                            }
                            if response.clicked() {
                                sort_clicked = Some(i);
                            }
                            if elided {
                                response.on_hover_text(*label);
                            }
                            if has_grip {
                                let grip = egui::Rect::from_min_max(
                                    egui::pos2(right, rect.top()),
                                    rect.max,
                                );
                                widths.divider(ui, grip, table_id.with(("divider", i)), i, label);
                            }
                        });
                    }
                })
                .body(|mut body| {
                    let mut body_area = area;
                    body_area.min.y += HEADER_HEIGHT;
                    let focus_painter = body.ui_mut().painter().with_clip_rect(body_area);
                    body.rows(line, rows.len(), |mut row| {
                        let data = &rows[row.index()];
                        let identity = menu.as_ref().map(|m| (m.identity)(&data.key));
                        row.set_selected(selected == Some(&data.key));
                        for cell in &data.cells {
                            let (_, cell_response) = row.col(|ui| {
                                if palette.contrast && selected == Some(&data.key) {
                                    ui.visuals_mut().override_text_color =
                                        Some(palette.on_selected);
                                    ui.visuals_mut().weak_text_color = Some(palette.on_selected);
                                }
                                if !cell.numeric {
                                    ui.add_space(8.0);
                                }
                                if let Some((on, can_change, hint)) = cell.status {
                                    let (mark, _) =
                                        ui.allocate_exact_size(egui::vec2(9., 12.), Sense::hover());
                                    let color = if palette.contrast {
                                        ui.visuals().text_color()
                                    } else if on {
                                        palette.green
                                    } else {
                                        ui.visuals().weak_text_color()
                                    };
                                    if on {
                                        ui.painter().circle_filled(mark.center(), 3., color);
                                    } else {
                                        ui.painter().circle_stroke(
                                            mark.center(),
                                            3.,
                                            egui::Stroke::new(1.0_f32, color),
                                        );
                                    }
                                    ui.add_space(3.);
                                    ui.spacing_mut().button_padding = egui::vec2(5., 1.);
                                    let button = |ui: &mut Ui| {
                                        if palette.contrast {
                                            ui.visuals_mut().override_text_color = None;
                                        }
                                        ui.add_enabled(
                                            can_change,
                                            egui::Button::new(&cell.text).truncate(),
                                        )
                                    };
                                    // A refresh can replace the row between mouse-down and release.
                                    let state = if let Some(id) = identity {
                                        ui.push_id((id, on), button).inner
                                    } else {
                                        button(ui)
                                    };
                                    if state
                                        .on_hover_text(hint)
                                        .on_disabled_hover_text(hint)
                                        .clicked()
                                    {
                                        clicked = Some(data.key.clone());
                                        toggled = Some(data.key.clone());
                                        ui.memory_mut(|m| m.request_focus(focus_id));
                                    }
                                    return;
                                }
                                let display = if cell.missing.is_some() {
                                    egui::RichText::new(&cell.text).weak()
                                } else {
                                    egui::RichText::new(&cell.text)
                                };
                                let label = egui::Label::new(display).selectable(false).truncate();
                                if cell.numeric {
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.add_space(7.);
                                            ui.add(label);
                                        },
                                    );
                                } else {
                                    ui.add(label);
                                }
                            });
                            if let Some(reason) = cell.missing {
                                cell_response.on_hover_text(reason);
                            } else if cell.status.is_none() {
                                cell_response.on_hover_text(
                                    if cell.numeric && cell.text.ends_with('*') {
                                        format!(
                                            "{}\n* Сумма по процессам с доступным замером.",
                                            cell.text
                                        )
                                    } else {
                                        cell.text.clone()
                                    },
                                );
                            }
                        }
                        let response = row.response();
                        if response.contains_pointer()
                            && response.ctx.input(|i| i.pointer.any_pressed())
                        {
                            response
                                .ctx
                                .data_mut(|d| d.insert_temp(pressed_id, data.key.clone()));
                        }
                        let release = response.clicked() || response.secondary_clicked();
                        let intended = !release
                            || response
                                .ctx
                                .data(|d| d.get_temp::<K>(pressed_id).as_ref() == Some(&data.key));
                        if release && intended {
                            clicked = Some(data.key.clone());
                            response.ctx.memory_mut(|m| m.request_focus(focus_id));
                        }
                        if focus.has_focus() && selected == Some(&data.key) {
                            focus_painter.rect_stroke(
                                response.rect.shrink(1.),
                                2.,
                                focus.ctx.style().visuals.selection.stroke,
                                egui::StrokeKind::Inside,
                            );
                        }
                        if intended && let (Some(m), Some(id)) = (menu.as_mut(), identity) {
                            egui::Popup::context_menu(&response)
                                .id(table_id.with(id))
                                .show(|ui| (m.show)(ui, &data.key));
                        }
                    });
                });
        });
    if let Some(index) = sort_clicked {
        sort.descending = sort.column == index && !sort.descending;
        sort.column = index;
    }
    (clicked, toggled)
}

pub fn matches(query: &str, values: &[&str]) -> bool {
    let query = query.trim().to_lowercase();
    query.is_empty() || values.iter().any(|s| s.to_lowercase().contains(&query))
}

pub fn bytes(v: f64) -> String {
    let (amount, unit) = if v >= 1_099_511_627_776.0 {
        (v / 1_099_511_627_776.0, "ТиБ")
    } else if v >= 1_073_741_824.0 {
        (v / 1_073_741_824.0, "ГиБ")
    } else if v >= 1_048_576.0 {
        (v / 1_048_576.0, "МиБ")
    } else if v >= 1024.0 {
        (v / 1024.0, "КиБ")
    } else {
        return format!("{v:.0} Б");
    };
    format!("{amount:.1} {unit}").replace('.', ",")
}
pub fn percent(v: f64) -> String {
    format!("{v:.1} %").replace('.', ",")
}
pub fn rate(v: f64) -> String {
    format!("{}/с", bytes(v))
}
pub fn duration(v: f64) -> String {
    let s = v as u64;
    format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}
