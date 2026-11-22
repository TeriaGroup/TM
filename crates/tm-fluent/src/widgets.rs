use crate::{Palette, section};
use egui::{
    self, Align, Button, Frame, Label, Margin, Response, RichText, Sense, Stroke, StrokeKind, Ui,
    WidgetInfo, WidgetType, vec2,
};

pub fn keycap(ui: &mut Ui, label: &str) {
    let p = Palette::get(ui.ctx());
    Frame::new()
        .fill(p.control)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(4)
        .inner_margin(Margin::symmetric(5, 1))
        .show(ui, |ui| {
            ui.add(
                Label::new(RichText::new(label).small().color(if p.contrast {
                    ui.visuals().widgets.inactive.fg_stroke.color
                } else {
                    p.muted
                }))
                .selectable(false),
            )
        });
}
/// Command bars share the same label even when the narrow layout shows just its symbol.
pub fn toolbar_button(
    ui: &mut Ui,
    icon: char,
    name: &str,
    caption: bool,
    size: egui::Vec2,
) -> Response {
    let icon_font = egui::FontId::new(16., egui::FontFamily::Name("icons".into()));
    let has_icons =
        ui.fonts(|f| f.families().contains(&icon_font.family) && f.has_glyph(&icon_font, icon));
    let mut job = egui::text::LayoutJob::default();
    // Render the actual label when the application hasn't registered the symbol font.
    if has_icons {
        job.append(
            &icon.to_string(),
            0.,
            egui::TextFormat::simple(icon_font, egui::Color32::PLACEHOLDER),
        );
    }
    if caption || !has_icons {
        job.append(
            name,
            if has_icons { 6. } else { 0. },
            egui::TextFormat::simple(
                egui::TextStyle::Button.resolve(ui.style()),
                egui::Color32::PLACEHOLDER,
            ),
        );
    }
    let p = Palette::get(ui.ctx());
    let button = Button::new(job)
        .min_size(size)
        .frame_when_inactive(p.contrast);
    let r = if caption {
        ui.add(button)
    } else {
        let padding = ui.spacing().button_padding;
        ui.spacing_mut().button_padding = vec2(((size.x - 16.) * 0.5).clamp(1., 4.), 1.);
        let r = ui.add_sized(size, button.truncate());
        ui.spacing_mut().button_padding = padding;
        r
    };
    r.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), name));
    if r.has_focus() {
        ui.painter().rect_stroke(
            r.rect.shrink(1.),
            4,
            Stroke::new(1.5_f32, if p.contrast { p.on_selected } else { p.accent }),
            StrokeKind::Inside,
        );
    }
    r
}
/// Keep adjacent actions fixed while busy, and never request animation frames for a hidden
/// indicator or for a user who disabled Windows animations.
pub fn busy(ui: &mut Ui, visible: bool) {
    let size = ui.spacing().interact_size.y;
    let (rect, r) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    if !visible {
        return;
    }
    r.widget_info(|| WidgetInfo::labeled(WidgetType::ProgressIndicator, true, "Выполнение"));
    if ui.style().animation_time > 0. {
        egui::Spinner::new()
            .color(ui.visuals().text_color())
            .paint_at(ui, rect);
    } else {
        for dx in [-4., 0., 4.] {
            ui.painter().circle_filled(
                rect.center() + vec2(dx, 0.),
                1.4,
                ui.visuals().text_color(),
            );
        }
    }
}
pub fn accent_button(ui: &mut Ui, label: &str, enabled: bool) -> Response {
    let p = Palette::get(ui.ctx());
    let button = if enabled {
        Button::new(RichText::new(label).color(p.on_accent)).fill(p.accent)
    } else {
        Button::new(label)
    };
    let r = ui.add_enabled(enabled, button.min_size(vec2(72., 30.)));
    if r.has_focus() {
        ui.painter().rect_stroke(
            r.rect.shrink(2.),
            3,
            Stroke::new(1.5_f32, p.on_accent),
            StrokeKind::Inside,
        );
    }
    r
}
pub fn tab<T: PartialEq>(ui: &mut Ui, current: &mut T, value: T, title: &str) -> Response {
    let selected = *current == value;
    let p = Palette::get(ui.ctx());
    let label = if selected {
        RichText::new(title).color(p.on_selected)
    } else {
        RichText::new(title)
    };
    let mut r = ui.add(
        Button::selectable(selected, label)
            .frame_when_inactive(selected || p.contrast)
            .min_size(vec2(0., 28.)),
    );
    if selected {
        ui.painter().rect_filled(
            egui::Rect::from_center_size(r.rect.center_bottom() - vec2(0., 1.5), vec2(16., 2.5)),
            1,
            if p.contrast { p.on_selected } else { p.accent },
        );
    }
    if r.clicked() && !selected {
        *current = value;
        r.mark_changed();
    }
    r.widget_info(|| {
        WidgetInfo::selected(
            WidgetType::SelectableLabel,
            ui.is_enabled(),
            selected || r.changed(),
            title,
        )
    });
    r.ctx.accesskit_node_builder(r.id, |n| {
        n.set_role(egui::accesskit::Role::Tab);
        n.clear_toggled();
        n.set_selected(selected || r.changed());
    });
    r
}
/// The entire row is one keyboard- and accessibility-focusable checkbox, including its caption.
pub fn switch_row(ui: &mut Ui, label: &str, summary: &str, checked: &mut bool) -> Response {
    let p = Palette::get(ui.ctx());
    let w = ui.available_width().max(1.);
    let tw = (w - 74.).max(1.);
    let layout = |s: &str, style: egui::TextStyle, color| {
        ui.painter()
            .layout(s.to_owned(), style.resolve(ui.style()), color, tw)
    };
    let title = layout(label, egui::TextStyle::Body, p.ink);
    let sub = layout(summary, egui::TextStyle::Small, p.muted);
    let height = (title.size().y
        + if summary.is_empty() {
            0.
        } else {
            sub.size().y + 2.
        }
        + 14.)
        .max(40.);
    let (rect, mut r) = ui.allocate_exact_size(vec2(w, height), Sense::click());
    if r.clicked() {
        *checked = !*checked;
        r.mark_changed();
    }
    r.widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, ui.is_enabled(), *checked, label));
    r.ctx
        .accesskit_node_builder(r.id, |n| n.set_description(summary));
    if ui.is_rect_visible(rect) {
        if r.hovered() && !p.contrast {
            ui.painter().rect_filled(rect, 4, p.hover);
        }
        let x = rect.left() + 8.;
        let y = rect.center().y - (height - 14.) / 2.;
        let h = title.size().y;
        ui.painter().galley(egui::pos2(x, y), title, p.ink);
        if !summary.is_empty() {
            ui.painter().galley(egui::pos2(x, y + h + 2.), sub, p.muted);
        }
        let track = egui::Rect::from_center_size(
            egui::pos2(rect.right() - 28., rect.center().y),
            vec2(40., 20.),
        );
        let (fill, edge, knob) = if *checked {
            (p.accent, p.accent, p.on_accent)
        } else {
            (p.surface, p.muted, p.muted)
        };
        ui.painter().rect(
            track,
            10,
            fill,
            Stroke::new(1.0_f32, edge),
            StrokeKind::Inside,
        );
        ui.painter().circle_filled(
            egui::pos2(
                if *checked {
                    track.right() - 10.
                } else {
                    track.left() + 10.
                },
                track.center().y,
            ),
            6.,
            knob,
        );
        if r.has_focus() {
            ui.painter().rect_stroke(
                rect.shrink(1.),
                4,
                Stroke::new(2.0_f32, p.ink),
                StrokeKind::Inside,
            );
        }
    }
    r
}
#[derive(Clone, Copy)]
pub enum Tone {
    Info,
    Warning,
    Error,
}
pub fn notice<R>(
    ui: &mut Ui,
    tone: Tone,
    title: &str,
    message: &str,
    body: impl FnOnce(&mut Ui) -> R,
) -> R {
    let p = Palette::get(ui.ctx());
    let ink = match tone {
        Tone::Info => p.accent,
        Tone::Warning => ui.visuals().warn_fg_color,
        Tone::Error => ui.visuals().error_fg_color,
    };
    let mark = if p.contrast { p.ink } else { ink };
    let panel = Frame::new()
        .fill(if p.contrast {
            p.surface
        } else {
            p.surface.lerp_to_gamma(ink, 0.055)
        })
        .corner_radius(5)
        .stroke(Stroke::new(1.0_f32, p.border))
        .inner_margin(Margin::symmetric(12, 7))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.with_layout(egui::Layout::top_down(Align::Min), |ui| {
                ui.label(section(ui, title, 15.));
                if !message.is_empty() {
                    ui.add(Label::new(message).wrap());
                }
                body(ui)
            })
            .inner
        });
    let rect = panel.response.rect;
    ui.painter().vline(
        rect.left() + 2.,
        rect.top() + 5. ..=rect.bottom() - 5.,
        Stroke::new(2.0_f32, mark),
    );
    panel.inner
}
