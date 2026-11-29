use eframe::egui::{self, Sense, Stroke, Ui};

/// Plot discrete samples at their real X coordinates. Missing readings break a line.
/// The caller supplies labels and a keyboard-accessible numeric alternative.
pub(super) fn show<const N: usize>(
    ui: &mut Ui,
    rows: &[(f64, [Option<f64>; N])],
    domain: [f64; 2],
    max_gap: f64,
    selected: Option<f64>,
    format_scale: impl Fn(f64) -> String,
) -> Option<usize> {
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), 90.),
        if selected.is_some() {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 3., ui.visuals().extreme_bg_color);
    let mut rect = rect.shrink(4.);
    let peak = rows
        .iter()
        .flat_map(|(_, v)| v.iter().flatten().copied())
        .fold(0., f64::max);
    painter.text(
        rect.left_top(),
        egui::Align2::LEFT_TOP,
        format_scale(peak),
        egui::TextStyle::Small.resolve(ui.style()),
        ui.visuals().text_color(),
    );
    rect.min.y += ui.text_style_height(&egui::TextStyle::Small) + 2.;
    let x = |t: f64| {
        egui::lerp(
            rect.x_range(),
            ((t - domain[0]) / (domain[1] - domain[0]).max(f64::EPSILON)).clamp(0., 1.) as f32,
        )
    };
    let colors = [
        ui.visuals().hyperlink_color,
        ui.visuals().warn_fg_color,
        ui.visuals().strong_text_color(),
    ];
    for i in 0..N {
        let mut last = None;
        for &(t, v) in rows {
            if let Some(value) = v[i] {
                let pos = egui::pos2(
                    x(t),
                    egui::lerp(
                        rect.bottom()..=rect.top(),
                        (value / peak.max(f64::EPSILON)).clamp(0., 1.) as f32,
                    ),
                );
                if let Some((prev, from)) = last
                    && t - prev <= max_gap
                {
                    painter.line_segment([from, pos], Stroke::new(1.5_f32, colors[i % 3]));
                }
                painter.circle_filled(pos, 1.8, colors[i % 3]);
                last = Some((t, pos));
            } else {
                last = None;
            }
        }
    }
    if let Some(t) = selected {
        painter.vline(
            x(t),
            rect.y_range(),
            Stroke::new(1_f32, ui.visuals().text_color()),
        );
    }
    let pos = response
        .interact_pointer_pos()
        .filter(|_| response.clicked())?;
    rows.iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| (x(a.0) - pos.x).abs().total_cmp(&(x(b.0) - pos.x).abs()))
        .map(|(i, _)| i)
}
