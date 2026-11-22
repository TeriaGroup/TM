use crate::Palette;
use egui::{
    self, Align2, Color32, FontId, Rect, Response, Sense, Stroke, StrokeKind, TextStyle, Ui,
    WidgetInfo, WidgetType, pos2, vec2,
};

/// One-line text inside a measured column. Returns whether the full text needs a tooltip.
pub fn fitted_text(
    ui: &Ui,
    text: &str,
    font: FontId,
    color: Color32,
    bounds: Rect,
    anchor: Align2,
) -> bool {
    if !bounds.is_positive() {
        return !text.is_empty();
    }
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(bounds.width());
    let galley = ui.painter().layout_job(job);
    let elided = galley.elided;
    let target = anchor.align_size_within_rect(galley.size(), bounds);
    ui.painter()
        .with_clip_rect(bounds)
        .galley(target.min, galley, color);
    elided
}

/// Reveal a virtual row, including one which hasn't been materialized this frame.
/// `ui` is the child passed by `ScrollArea::show_rows`.
pub fn reveal_row(ui: &Ui, first: usize, target: usize, height: f32) {
    let top = ui.max_rect().top()
        + (target as f32 - first as f32) * (height + ui.spacing().item_spacing.y);
    ui.scroll_to_rect_animation(
        Rect::from_min_size(pos2(ui.max_rect().left(), top), vec2(1., height)),
        None,
        egui::style::ScrollAnimation::none(),
    );
}

/// A compact link with a numeric reading. An unavailable measurement has no filled bar.
pub fn meter_link(ui: &mut Ui, label: &str, value: Option<f32>, enabled: bool) -> Response {
    let p = Palette::get(ui.ctx());
    let value = value.filter(|v| v.is_finite()).map(|v| v.clamp(0., 100.));
    let text = value.map_or_else(|| "—".into(), |v| format!("{v:.0} %"));
    ui.add_enabled_ui(enabled, |ui| {
        let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 34.), Sense::click());
        let hot = r.hovered() || r.has_focus();
        let ink = if hot { p.on_control } else { p.ink };
        if hot {
            ui.painter().rect_filled(rect, 4, p.hover);
        }
        let inner = rect.shrink2(vec2(9., 4.));
        let cap = Rect::from_min_max(inner.min, pos2(inner.right(), inner.bottom() - 6.));
        let font = TextStyle::Small.resolve(ui.style());
        fitted_text(ui, label, font.clone(), ink, cap, Align2::LEFT_CENTER);
        fitted_text(ui, &text, font, ink, cap, Align2::RIGHT_CENTER);
        let track = Rect::from_min_size(
            pos2(inner.left(), inner.bottom() - 2.),
            vec2(inner.width(), 2.),
        );
        ui.painter().rect_filled(track, 1, p.border);
        if let Some(v) = value
            && v > 0.
        {
            ui.painter().rect_filled(
                Rect::from_min_size(track.min, vec2(track.width() * v / 100., 2.)),
                1,
                if p.contrast { ink } else { p.accent },
            );
        }
        if r.has_focus() {
            ui.painter().rect_stroke(
                rect.shrink(1.),
                4,
                Stroke::new(1.5_f32, ink),
                StrokeKind::Inside,
            );
        }
        r.widget_info(|| {
            WidgetInfo::labeled(
                WidgetType::Button,
                ui.is_enabled(),
                format!("{label}: {text}. Открыть обзор устройства"),
            )
        });
        r.on_hover_text(format!("{label}: {text}. Открыть обзор устройства"))
    })
    .inner
}
