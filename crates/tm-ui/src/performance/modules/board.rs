use crate::performance::Theme;
use eframe::egui::{
    self, Align2, Id, Key, Modifiers, Painter, Rect, Sense, Stroke, StrokeKind, TextStyle, Ui,
    Vec2, pos2, vec2,
};
use tm_fluent::{Palette, fitted_text};
use tm_windows::i18n::{fmt_tr, tr};
use tm_windows::performance::{Kind, memory::Dimm};

const PAGE: usize = 8;
const GAP: f32 = 4.;

/// Coordinates relative to the panel. Use the actual caption widths to decide whether
/// the firmware-order schematic fits; the compact list has no physical topology to imply.
struct Layout {
    size: Vec2,
    cpu: Option<Rect>,
    slots: Vec<Rect>,
    columns: usize,
}
impl Layout {
    fn new(width: f32, count: usize, caption: f32, title_height: f32, small_height: f32) -> Self {
        let padding = 8_f32.min(width / 8.);
        let inner = width - 2. * padding;
        let cpu_width = (title_height + 30.).max(52.);
        let bank = inner >= cpu_width + (caption + 18. + GAP) * count as f32;
        let lines = title_height + 2. + small_height;
        let columns = if bank {
            count
        } else if count > 1 && inner >= 2. * (caption + 60.) + GAP {
            2
        } else {
            1
        };
        let height = if bank {
            lines + 43.
        } else {
            (lines + 10.).max(42.)
        };
        let cell_width = if bank {
            (inner - cpu_width - count as f32 * GAP) / count as f32
        } else {
            (inner - (columns - 1) as f32 * GAP) / columns as f32
        };
        let left = if count > 4 { count / 2 } else { 0 };
        let cpu = bank.then(|| {
            Rect::from_min_size(
                pos2(padding + left as f32 * (cell_width + GAP), padding),
                vec2(cpu_width, height),
            )
        });
        let slots = (0..count)
            .map(|i| {
                let col = i % columns;
                let x = padding
                    + col as f32 * (cell_width + GAP)
                    + if bank && i >= left {
                        cpu_width + GAP
                    } else {
                        0.
                    };
                let y = padding + (i / columns) as f32 * (height + GAP);
                Rect::from_min_size(pos2(x, y), vec2(cell_width, height))
            })
            .collect();
        let rows = count.div_ceil(columns);
        Self {
            size: vec2(width, 2. * padding + rows as f32 * (height + GAP) - GAP),
            cpu,
            slots,
            columns,
        }
    }
}

fn cpu(ui: &Ui, cell: Rect, p: Palette) {
    let size = Vec2::splat((cell.width() - 12.).min(cell.height() - 8.));
    let chip = Rect::from_center_size(cell.center(), size);
    let paint = ui.painter();
    paint.rect(
        chip,
        4,
        p.control,
        Stroke::new(1.0_f32, p.border),
        StrokeKind::Inside,
    );
    for side in [-1., 1.] {
        let x = chip.center().x + side * size.x * 0.5;
        for y in [-6., 0., 6.] {
            paint.line_segment(
                [
                    pos2(x, chip.center().y + y),
                    pos2(x + side * 3., chip.center().y + y),
                ],
                Stroke::new(1.0_f32, p.border),
            );
        }
    }
    paint.text(
        chip.center(),
        Align2::CENTER_CENTER,
        "ЦП",
        TextStyle::Button.resolve(ui.style()),
        p.on_control,
    );
}

fn dimm_icon(paint: &Painter, rect: Rect, occupied: bool, color: egui::Color32) {
    let edge = Stroke::new(1.5_f32, color);
    if !occupied {
        let rail = Rect::from_center_size(rect.center(), vec2(rect.width(), 4.));
        paint.rect_stroke(rail, 1, edge, StrokeKind::Inside);
        for x in [rail.left(), rail.right()] {
            paint.vline(x, (rail.top() - 2.0)..=(rail.bottom() + 2.0), edge);
        }
        return;
    }
    let body = Rect::from_min_max(rect.min, rect.right_bottom() - vec2(0., 2.));
    paint.rect_stroke(body, 2, edge, StrokeKind::Inside);
    let inner = body.shrink2(vec2(3., 3.));
    let step = inner.width() / 3.;
    for i in 0..3 {
        let chip = Rect::from_min_size(
            inner.min + vec2(i as f32 * step, 0.),
            vec2((step - 2.).max(1.), inner.height()),
        );
        paint.rect_filled(chip, 1, color);
    }
    let notch = rect.left() + rect.width() * 0.62;
    paint.hline((rect.left() + 3.)..=(notch - 2.), rect.bottom(), edge);
    paint.hline((notch + 2.)..=(rect.right() - 3.), rect.bottom(), edge);
}

struct Caption {
    title: String,
    state: String,
    name: String,
}
impl Caption {
    fn new(index: usize, d: &Dimm) -> Self {
        let title = fmt_tr("Слот {0}", &[(index + 1).to_string()]);
        let state = if d.empty {
            "Свободен".into()
        } else {
            d.capacity.map_or_else(
                || "Занят".into(),
                |n| crate::management::format_bytes(n as f64),
            )
        };
        Self {
            name: format!("{title}: {}", super::slot_label(d)),
            title,
            state,
        }
    }
}

struct Slot<'a> {
    rect: Rect,
    caption: &'a Caption,
    occupied: bool,
    selected: bool,
    compact: bool,
}
impl Slot<'_> {
    fn paint(&self, ui: &Ui, response: &egui::Response, p: Palette, memory: &Theme) {
        let rect = self.rect;
        if !ui.is_rect_visible(rect) {
            return;
        }
        let (ink, secondary, bg) = if self.selected {
            (
                p.on_selected,
                if p.contrast { p.on_selected } else { p.ink },
                Some(p.selected),
            )
        } else if response.hovered() {
            (p.on_control, p.on_control, Some(p.hover))
        } else {
            (p.ink, p.muted, None)
        };
        let paint = ui.painter_at(rect);
        if let Some(bg) = bg {
            paint.rect_filled(rect, 4, bg);
        }
        if self.selected {
            let mark =
                Rect::from_center_size(pos2(rect.left() + 2., rect.center().y), vec2(3., 19.));
            paint.rect_filled(mark, 2, if p.contrast { ink } else { memory.line });
        }
        if response.has_focus() {
            paint.rect_stroke(
                rect.shrink(1.),
                4,
                Stroke::new(1.5_f32, if p.contrast { ink } else { p.accent }),
                StrokeKind::Inside,
            );
        }
        let small = TextStyle::Small.resolve(ui.style());
        let title = TextStyle::Button.resolve(ui.style());
        let top_h = ui.text_style_height(&TextStyle::Button);
        let sub_h = ui.text_style_height(&TextStyle::Small);
        let (anchor, left, right, top, icon) = if self.compact {
            let show_icon = rect.width() >= 116.;
            let icon = show_icon.then(|| {
                Rect::from_center_size(pos2(rect.left() + 22., rect.center().y), vec2(25., 13.))
            });
            (
                Align2::LEFT_CENTER,
                rect.left() + if show_icon { 42. } else { 8. },
                rect.right() - 6.,
                rect.center().y - (top_h + 2. + sub_h) / 2.,
                icon,
            )
        } else {
            let icon =
                Rect::from_center_size(pos2(rect.center().x, rect.top() + 17.), vec2(35., 16.));
            (
                Align2::CENTER_CENTER,
                rect.left() + 4.,
                rect.right() - 4.,
                rect.top() + 34.,
                Some(icon),
            )
        };
        if let Some(icon) = icon {
            let color = if p.contrast {
                ink
            } else if self.occupied {
                memory.line
            } else {
                secondary
            };
            dimm_icon(&paint, icon, self.occupied, color);
        }
        let title_rect = Rect::from_min_max(pos2(left, top), pos2(right, top + top_h));
        let info_rect = Rect::from_min_max(
            pos2(left, top + top_h + 2.),
            pos2(right, top + top_h + 2. + sub_h),
        );
        fitted_text(ui, &self.caption.title, title, ink, title_rect, anchor);
        fitted_text(ui, &self.caption.state, small, secondary, info_rect, anchor);
    }
}

fn navigate(ui: &Ui, id: Id, index: usize, len: usize, step: Option<usize>) -> Option<usize> {
    if egui::Popup::is_any_open(ui.ctx()) || !ui.memory(|m| m.is_above_modal_layer(ui.layer_id())) {
        return None;
    }
    ui.memory_mut(|m| {
        m.set_focus_lock_filter(
            id,
            egui::EventFilter {
                horizontal_arrows: true,
                vertical_arrows: step.is_some(),
                ..Default::default()
            },
        )
    });
    ui.input_mut(|input| {
        let mut key = |k| input.consume_key(Modifiers::NONE, k);
        if key(Key::ArrowRight) {
            Some((index + 1).min(len - 1))
        } else if key(Key::ArrowLeft) {
            Some(index.saturating_sub(1))
        } else if let Some(n) = step
            && key(Key::ArrowDown)
        {
            Some((index + n).min(len - 1))
        } else if let Some(n) = step
            && key(Key::ArrowUp)
        {
            Some(index.saturating_sub(n))
        } else if key(Key::Home) {
            Some(0)
        } else if key(Key::End) {
            Some(len - 1)
        } else {
            None
        }
    })
}

pub(super) fn show(ui: &mut Ui, all: &[Dimm], selected: usize) -> Option<usize> {
    if all.is_empty() {
        return None;
    }
    let base = selected / PAGE * PAGE;
    let items = &all[base..all.len().min(base + PAGE)];
    let p = Palette::get(ui.ctx());
    let memory = Theme::for_ui(Kind::Memory, ui);
    let captions: Vec<_> = items
        .iter()
        .enumerate()
        .map(|(i, d)| Caption::new(base + i, d))
        .collect();
    let widest = captions
        .iter()
        .flat_map(|c| [(&c.title, TextStyle::Button), (&c.state, TextStyle::Small)])
        .map(|(txt, font)| {
            ui.painter()
                .layout_no_wrap(txt.clone(), font.resolve(ui.style()), p.ink)
                .size()
                .x
        })
        .fold(48., f32::max);
    let layout = Layout::new(
        ui.available_width().max(1.),
        items.len(),
        widest,
        ui.text_style_height(&TextStyle::Button),
        ui.text_style_height(&TextStyle::Small),
    );
    let (_, bounds) = ui.allocate_space(layout.size);
    let offset = bounds.min.to_vec2();
    let root = ui.make_persistent_id("memory-slot-map");
    ui.painter().rect(
        bounds.shrink(0.5),
        5,
        p.surface,
        Stroke::new(1.0_f32, p.border),
        StrokeKind::Inside,
    );
    if let Some(cell) = layout.cpu {
        cpu(ui, cell.translate(offset), p);
    }
    let mut picked = None;
    let mut responses = Vec::with_capacity(items.len());
    for (i, (d, local)) in items.iter().zip(&layout.slots).enumerate() {
        let idx = base + i;
        let rect = local.translate(offset);
        let id = root.with(d.handle);
        let response = ui
            .interact(rect, id, Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if response.clicked() {
            picked = Some(idx);
            response.request_focus();
        }
        if response.gained_focus() && !response.clicked() {
            response.scroll_to_me(None);
        }
        if response.has_focus()
            && let Some(next) = navigate(
                ui,
                id,
                idx,
                all.len(),
                layout.cpu.is_none().then_some(layout.columns),
            )
        {
            picked = Some(next);
            ui.memory_mut(|m| m.request_focus(root.with(all[next].handle)));
            ui.ctx().request_repaint();
        }
        responses.push(response);
    }
    for (i, ((d, caption), response)) in items.iter().zip(&captions).zip(responses).enumerate() {
        let active = picked.unwrap_or(selected) == base + i;
        response.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::WidgetType::RadioButton,
                ui.is_enabled(),
                active,
                &caption.name,
            )
        });
        Slot {
            rect: response.rect,
            caption,
            occupied: !d.empty,
            selected: active,
            compact: layout.cpu.is_none(),
        }
        .paint(ui, &response, p, &memory);
        response.on_hover_text(&caption.name);
    }
    if all.len() > PAGE {
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(base > 0, egui::Button::new(tr("Назад")))
                .on_hover_text(tr("Предыдущие слоты"))
                .clicked()
            {
                picked = base.checked_sub(PAGE);
            }
            ui.label(fmt_tr(
                "Слоты {0}–{1} из {2}",
                &[
                    (base + 1).to_string(),
                    (base + items.len()).to_string(),
                    all.len().to_string(),
                ],
            ));
            if ui
                .add_enabled(base + PAGE < all.len(), egui::Button::new(tr("Далее")))
                .on_hover_text(tr("Следующие слоты"))
                .clicked()
            {
                picked = Some(base + PAGE);
            }
        });
    }
    picked
}

#[cfg(test)]
mod tests;
