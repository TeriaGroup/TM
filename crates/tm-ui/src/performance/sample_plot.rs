use eframe::egui::{self, Align2, Color32, Pos2, Sense, Shape, Stroke, StrokeKind, Ui};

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
    let palette = tm_fluent::Palette::get(ui.ctx());
    let (outer, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), 104.),
        if selected.is_some() {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let painter = ui.painter_at(outer);
    let bg = if palette.contrast {
        ui.visuals().extreme_bg_color
    } else {
        palette.surface.lerp_to_gamma(palette.ink, 0.025)
    };
    painter.rect(
        outer,
        6.0,
        bg,
        Stroke::new(1.0_f32, palette.border.gamma_multiply(0.8)),
        StrokeKind::Inside,
    );

    let small_font = egui::TextStyle::Small.resolve(ui.style());
    let label_h = ui.text_style_height(&egui::TextStyle::Small);
    let mut rect = outer.shrink2(egui::vec2(10.0, 6.0));
    let peak = rows
        .iter()
        .flat_map(|(_, v)| v.iter().flatten().copied())
        .fold(0., f64::max);

    painter.text(
        rect.left_top(),
        Align2::LEFT_TOP,
        format_scale(peak),
        small_font.clone(),
        palette.muted,
    );
    let left_label = format!("{:.0} с", domain[0]);
    let right_label = if domain[1] > 0.0 {
        format!("+{:.0} с", domain[1])
    } else {
        "0 с".to_owned()
    };
    rect.min.y += label_h + 4.0;
    rect.max.y -= label_h + 2.0;

    painter.text(
        egui::pos2(rect.left(), outer.bottom() - 4.0),
        Align2::LEFT_BOTTOM,
        left_label,
        small_font.clone(),
        palette.muted,
    );
    painter.text(
        egui::pos2(rect.right(), outer.bottom() - 4.0),
        Align2::RIGHT_BOTTOM,
        right_label,
        small_font.clone(),
        palette.muted,
    );

    if rect.height() <= 4.0 || rect.width() <= 4.0 {
        return None;
    }

    // Subtle horizontal gridlines (50% and baseline)
    let grid_stroke = Stroke::new(1.0_f32, palette.border.gamma_multiply(0.45));
    let mid_y = rect.center().y;
    painter.hline(rect.x_range(), mid_y, grid_stroke);
    painter.hline(
        rect.x_range(),
        rect.bottom(),
        Stroke::new(1.0_f32, palette.border.gamma_multiply(0.75)),
    );

    let x = |t: f64| {
        egui::lerp(
            rect.x_range(),
            ((t - domain[0]) / (domain[1] - domain[0]).max(f64::EPSILON)).clamp(0., 1.) as f32,
        )
    };
    let colors = [
        if palette.contrast {
            palette.ink
        } else {
            Color32::from_rgb(108, 162, 224)
        },
        if palette.contrast {
            palette.ink
        } else {
            ui.visuals().warn_fg_color
        },
        if palette.contrast {
            palette.ink
        } else {
            Color32::from_rgb(76, 178, 166)
        },
    ];

    if peak > 0.0 {
        for i in 0..N {
            let color = colors[i % colors.len()];
            let fill = color.gamma_multiply(if palette.contrast { 0.0 } else { 0.14 });
            let mut last: Option<(f64, Pos2)> = None;
            let mut segment_pts: Vec<Pos2> = Vec::new();
            let flush_area = |pts: &mut Vec<Pos2>| {
                if !palette.contrast && pts.len() >= 2 {
                    let mut mesh = egui::epaint::Mesh::default();
                    let base_y = rect.bottom();
                    for pair in pts.windows(2) {
                        let (a, b) = (pair[0], pair[1]);
                        let idx = mesh.vertices.len() as u32;
                        mesh.colored_vertex(a, fill);
                        mesh.colored_vertex(b, fill);
                        mesh.colored_vertex(egui::pos2(b.x, base_y), fill);
                        mesh.colored_vertex(egui::pos2(a.x, base_y), fill);
                        mesh.add_triangle(idx, idx + 1, idx + 2);
                        mesh.add_triangle(idx, idx + 2, idx + 3);
                    }
                    painter.add(Shape::mesh(mesh));
                }
                pts.clear();
            };
            for &(t, v) in rows {
                if let Some(value) = v[i] {
                    let pos = egui::pos2(
                        x(t),
                        egui::lerp(
                            rect.bottom()..=rect.top(),
                            (value / peak.max(f64::EPSILON)).clamp(0., 1.) as f32,
                        ),
                    );
                    if let Some((prev, from)) = last {
                        if t - prev <= max_gap {
                            painter.line_segment([from, pos], Stroke::new(1.8_f32, color));
                            segment_pts.push(pos);
                        } else {
                            flush_area(&mut segment_pts);
                            segment_pts.push(pos);
                        }
                    } else {
                        segment_pts.push(pos);
                    }
                    painter.circle_filled(pos, 2.0, color);
                    last = Some((t, pos));
                } else {
                    flush_area(&mut segment_pts);
                    last = None;
                }
            }
            flush_area(&mut segment_pts);
        }
    } else if !rows.is_empty() {
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            format_scale(0.0),
            small_font,
            palette.muted.gamma_multiply(0.85),
        );
    }

    if let Some(t) = selected {
        let sx = x(t);
        let cursor_col = if palette.contrast {
            palette.ink
        } else {
            palette.accent
        };
        painter.vline(sx, rect.y_range(), Stroke::new(1.5_f32, cursor_col));
        if peak > 0.0
            && let Some((_, vals)) = rows
                .iter()
                .min_by(|a, b| (a.0 - t).abs().total_cmp(&(b.0 - t).abs()))
        {
            for (i, val) in vals.iter().enumerate() {
                if let Some(v) = val {
                    let py = egui::lerp(
                        rect.bottom()..=rect.top(),
                        (v / peak.max(f64::EPSILON)).clamp(0., 1.) as f32,
                    );
                    let p = egui::pos2(sx, py);
                    painter.circle_filled(p, 4.5, cursor_col.gamma_multiply(0.28));
                    painter.circle_filled(p, 2.5, colors[i % colors.len()]);
                }
            }
        }
    }

    let pos = response
        .interact_pointer_pos()
        .filter(|_| response.clicked())?;
    rows.iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| (x(a.0) - pos.x).abs().total_cmp(&(x(b.0) - pos.x).abs()))
        .map(|(i, _)| i)
}
