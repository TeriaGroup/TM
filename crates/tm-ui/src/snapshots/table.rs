use super::{cpu, model::Difference, signed};
use eframe::egui::{
    self, Align2, Color32, Id, Key, Modifiers, Rect, Sense, Stroke, StrokeKind, TextStyle, Ui,
    pos2, vec2,
};
use tm_core::ProcessKey;
use tm_fluent::{Palette, fitted_text, reveal_row};

fn columns(ui: &Ui, rect: Rect, items: [&str; 4], ink: Color32, heading: bool) {
    let right = rect.right() - 8.;
    let cuts = [
        rect.left() + 8.,
        right - 290.,
        right - 192.,
        right - 90.,
        right,
    ];
    let style = if heading {
        TextStyle::Small
    } else {
        TextStyle::Body
    };
    for (i, s) in items.into_iter().enumerate() {
        let cell = Rect::from_min_max(
            pos2(cuts[i], rect.top()),
            pos2(cuts[i + 1] - if i < 2 { 7. } else { 0. }, rect.bottom()),
        );
        fitted_text(
            ui,
            s,
            style.resolve(ui.style()),
            ink,
            cell,
            if i < 2 {
                Align2::LEFT_CENTER
            } else {
                Align2::RIGHT_CENTER
            },
        );
    }
}
pub(super) fn show(
    ui: &mut Ui,
    diff: &Difference,
    indices: &[usize],
    selected: &mut Option<ProcessKey>,
    reset: bool,
    max_delta: u128,
) -> Option<ProcessKey> {
    let p = Palette::get(ui.ctx());
    let wide = ui.available_width() >= 575.;
    if wide {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 23.), Sense::hover());
        columns(
            ui,
            rect,
            ["Процесс и PID", "Наличие", "Изменение ОЗУ", "Время ЦП"],
            p.muted,
            true,
        );
        ui.interact(rect,ui.make_persistent_id("snapshot-scale-note"),Sense::hover()).on_hover_text("ОЗУ — изменение частного рабочего набора: рост вправо, убыль влево. Полосы сравниваются по наибольшему модулю изменения в отфильтрованном списке. ЦП — прирост процессорного времени по всем ядрам.");
    }
    ui.separator();
    let row_height = if wide {
        crate::appearance::row_height(ui).max(25.)
    } else {
        43.
    };
    let height = ui.available_height().max(row_height);
    let focus_id = Id::new("snapshot-result-list");
    let focus = ui.interact(
        Rect::from_min_size(
            ui.next_widget_position(),
            vec2(ui.available_width(), height),
        ),
        focus_id,
        Sense::focusable_noninteractive(),
    );
    focus.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Other,
            ui.is_enabled(),
            "Результаты сравнения. Стрелки выбирают процесс, Enter открывает сведения.",
        )
    });
    let mut scroll_to = None;
    let mut enter = None;
    if ui.is_enabled()
        && focus.has_focus()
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
        let old = indices
            .iter()
            .position(|&i| Some(diff.rows[i].key) == *selected);
        let last = indices.len() - 1;
        let step = (height / (row_height + ui.spacing().item_spacing.y))
            .floor()
            .max(1.) as usize;
        scroll_to = ui.input_mut(|i| {
            for (k, n) in [
                (Key::ArrowDown, old.map_or(0, |p| (p + 1).min(last))),
                (Key::ArrowUp, old.map_or(last, |p| p.saturating_sub(1))),
                (Key::Home, 0),
                (Key::End, last),
                (
                    Key::PageDown,
                    old.unwrap_or(0).saturating_add(step).min(last),
                ),
                (Key::PageUp, old.unwrap_or(last).saturating_sub(step)),
            ] {
                if i.consume_key(Modifiers::NONE, k) {
                    return Some(n);
                }
            }
            if i.consume_key(Modifiers::NONE, Key::Enter) {
                enter = *selected;
            }
            None
        });
        if let Some(n) = scroll_to {
            *selected = Some(diff.rows[indices[n]].key);
        }
    }
    let mut area = egui::ScrollArea::vertical()
        .id_salt("snapshot-rows")
        .animated(false)
        .max_height(height)
        .auto_shrink([false, false])
        .scroll_source(crate::appearance::table_scroll_source(ui));
    if reset {
        area = area.vertical_scroll_offset(0.);
    }
    area.show_rows(ui, row_height, indices.len(), |ui, range| {
        if let Some(i) = scroll_to {
            reveal_row(ui, range.start, i, row_height);
        }
        for n in range {
            let row = &diff.rows[indices[n]];
            let (_, rect) = ui.allocate_space(vec2(ui.available_width(), row_height));
            let response = ui.interact(rect, focus_id.with(row.key), Sense::click());
            let name = format!("{} · {}", row.name, row.key.pid);
            let delta = signed(row.delta());
            let time = cpu(row.ticks);
            if response.clicked() {
                *selected = Some(row.key);
                focus.request_focus();
            }
            if response.double_clicked() {
                enter = Some(row.key);
            }
            let active = *selected == Some(row.key);
            let hot = response.hovered() || response.has_focus();
            let ink = if active {
                p.on_selected
            } else if hot {
                p.on_control
            } else {
                p.ink
            };
            if active || hot {
                ui.painter()
                    .rect_filled(rect, 4, if active { p.selected } else { p.hover });
            }
            if active {
                ui.painter().vline(
                    rect.left() + 2.,
                    rect.top() + 5. ..=rect.bottom() - 5.,
                    Stroke::new(3.0_f32, if p.contrast { ink } else { p.accent }),
                );
            }
            if response.has_focus() || active && focus.has_focus() {
                ui.painter().rect_stroke(
                    rect.shrink(1.),
                    4,
                    Stroke::new(1.5_f32, ink),
                    StrokeKind::Inside,
                );
            }
            if wide {
                columns(
                    ui,
                    rect,
                    [&name, row.presence.label(), &delta, &time],
                    ink,
                    false,
                );
                if let Some(n) = row.delta() {
                    let center = rect.right() - 149.;
                    let y = rect.bottom() - 2.;
                    let pen = ui.painter();
                    pen.vline(
                        center,
                        y - 2.0..=y + 1.,
                        Stroke::new(1.0_f32, if p.contrast { ink } else { p.muted }),
                    );
                    if n != 0 && max_delta > 0 {
                        let w = (46. * n.unsigned_abs() as f64 / max_delta as f64).clamp(1., 46.)
                            as f32;
                        let end = center + if n > 0 { w } else { -w };
                        pen.hline(
                            center.min(end)..=center.max(end),
                            y,
                            Stroke::new(2.0_f32, if p.contrast { ink } else { p.accent }),
                        );
                    }
                }
            } else {
                let b = rect.shrink2(vec2(8., 2.));
                fitted_text(
                    ui,
                    &name,
                    TextStyle::Button.resolve(ui.style()),
                    ink,
                    b,
                    Align2::LEFT_TOP,
                );
                fitted_text(
                    ui,
                    &format!(
                        "{}   ·   ОЗУ {}   ·   ЦП {time}",
                        row.presence.label(),
                        delta
                    ),
                    TextStyle::Small.resolve(ui.style()),
                    ink,
                    b,
                    Align2::LEFT_BOTTOM,
                );
            }
            let label = format!(
                "{} · PID {}. {}. Изменение ОЗУ: {}. Время ЦП: {time}",
                row.name,
                row.key.pid,
                row.presence.label(),
                delta
            );
            response.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::WidgetType::SelectableLabel,
                    ui.is_enabled(),
                    active,
                    &label,
                )
            });
            response.on_hover_text(label);
        }
    });
    enter
}
