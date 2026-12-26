use super::{History, Theme};
use eframe::egui::{self, Color32, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2};
use std::time::Instant;
use tm_windows::i18n::{fmt_tr, tr};
use tm_windows::performance::{Series, Unit};

pub(super) fn scale(unit: Unit, limit: Option<f64>, values: impl Iterator<Item = f64>) -> f64 {
    if let Some(limit) = limit.filter(|v| v.is_finite() && *v > 0.0) {
        return limit;
    }
    let max = values.filter(|v| v.is_finite()).fold(0.0_f64, f64::max);
    if max <= 0.0 {
        return if unit == Unit::BitsPerSecond {
            1000.0
        } else {
            1.0
        };
    }
    let order = 10.0_f64.powf(max.log10().floor());
    let step = if max <= order {
        1.0
    } else if max <= 2.0 * order {
        2.0
    } else if max <= 5.0 * order {
        5.0
    } else {
        10.0
    };
    order * step
}

pub(super) struct Chart<'a> {
    pub series: Vec<(&'a Series, Option<&'a History>)>,
    pub at: Instant,
    pub span: f32,
    pub theme: Theme,
    pub grid: bool,
}
/// Allocate the scale first: a long engine name may elide but must never
/// push its scale into the scrollbar or the neighbouring plot.
pub(super) fn axis_header(ui: &mut Ui, scale: &str, left: impl FnOnce(&mut Ui)) -> egui::Response {
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let bound = ui
                .add(egui::Label::new(egui::RichText::new(scale).small().weak()).selectable(false));
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), left);
            bound
        })
        .inner
    })
    .inner
}
impl Chart<'_> {
    fn visible(&self, t: Instant) -> bool {
        t <= self.at && self.age(t) <= self.span
    }
    fn samples<'a>(&'a self, h: Option<&'a History>) -> impl Iterator<Item = (Instant, f64)> + 'a {
        h.into_iter().flatten().filter_map(|&(t, v)| {
            v.filter(|v| self.visible(t) && v.is_finite())
                .map(|v| (t, v))
        })
    }
    fn range(&self) -> (f64, f64) {
        let Some((meta, _)) = self.series.first() else {
            return (0., 1.);
        };
        let (min, max) = self
            .series
            .iter()
            .flat_map(|(_, h)| self.samples(*h))
            .fold((0f64, 0f64), |(lo, hi), (_, v)| (lo.min(v), hi.max(v)));
        (
            if min < 0. {
                -scale(meta.unit, None, [-min].into_iter())
            } else {
                0.
            },
            if min < 0. && max == 0. && meta.limit.is_none() {
                0.
            } else {
                scale(meta.unit, meta.limit, [max].into_iter())
            },
        )
    }
    fn normalized(value: f64, (lo, hi): (f64, f64)) -> f32 {
        ((value - lo) / (hi - lo)).clamp(0., 1.) as f32
    }
    fn statistics(&self) -> String {
        self.series
            .iter()
            .map(|(s, h)| {
                let mut n = 0;
                let mut min = f64::INFINITY;
                let mut max = f64::NEG_INFINITY;
                let mut mean = 0.;
                for (_, v) in self.samples(*h) {
                    n += 1;
                    min = min.min(v);
                    max = max.max(v);
                    mean += (v - mean) / f64::from(n);
                }
                if n == 0 {
                    fmt_tr(
                        "{0}: нет замеров",
                        &[tm_windows::i18n::translate(&s.label).into_owned()],
                    )
                } else {
                    fmt_tr(
                        "{0}: мин. {1} · сред. {2} · макс. {3} · замеров: {4}",
                        &[
                            tm_windows::i18n::translate(&s.label).into_owned(),
                            s.unit.format(Some(min)),
                            s.unit.format(Some(mean)),
                            s.unit.format(Some(max)),
                            n.to_string(),
                        ],
                    )
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
    fn tsv(&self) -> String {
        let mut out = vec![tr("Секунд до конца окна\tПоказатель\tЗначение\tЕдиница").to_owned()];
        for (s, h) in &self.series {
            for &(t, v) in (*h).into_iter().flatten().filter(|(t, _)| self.visible(*t)) {
                let val = v
                    .filter(|v| v.is_finite())
                    .map_or(String::new(), |v| v.to_string().replace('.', ","));
                out.push(format!(
                    "{}\t{}\t{val}\t{}",
                    format!("{:.3}", self.age(t)).replace('.', ","),
                    s.label.replace(['\r', '\n', '\t'], " "),
                    s.unit.base_symbol()
                ));
            }
        }
        out.join("\r\n")
    }
    fn age(&self, t: Instant) -> f32 {
        self.at.saturating_duration_since(t).as_secs_f32()
    }
    pub fn show(&self, ui: &mut Ui, height: f32) {
        let Some(&(series, _)) = self.series.first() else {
            ui.weak(tr("Нет рядов для графика"));
            return;
        };
        let (min, max) = self.range();
        let title = self
            .series
            .iter()
            .enumerate()
            .map(|(i, (s, _))| {
                if self.series.len() == 1 {
                    s.label.clone()
                } else {
                    format!("{} {}", if i == 0 { "━" } else { "╌" }, s.label)
                }
            })
            .collect::<Vec<_>>()
            .join(" / ");
        let bounds = if min < 0. {
            format!(
                "{} … {}",
                series.unit.format(Some(min)),
                series.unit.format(Some(max))
            )
        } else {
            series.unit.format(Some(max))
        };
        axis_header(ui, &bounds, |ui| {
            ui.add(egui::Label::new(egui::RichText::new(&title).small().strong()).truncate())
                .on_hover_text(&title);
        });
        self.plot(ui, height);
    }
    pub fn plot(&self, ui: &mut Ui, height: f32) {
        let palette = tm_fluent::Palette::get(ui.ctx());
        let (rect, response) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::click());
        self.paint(ui, rect);
        response.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::WidgetType::Button,
                true,
                tr("График: статистика и копирование"),
            )
        });
        if response.has_focus() {
            ui.painter().rect_stroke(
                rect.shrink(1.),
                0,
                if palette.contrast {
                    Stroke::new(2.0_f32, palette.ink)
                } else {
                    ui.visuals().selection.stroke
                },
                StrokeKind::Inside,
            );
        }
        let menu = |ui: &mut Ui| {
            ui.set_max_width(360.);
            ui.strong(fmt_tr("За последние {0} с", &[format!("{:.0}", self.span)]));
            ui.label(self.statistics());
            if ui.button(tr("Копировать значения (TSV)")).clicked() {
                ui.ctx().copy_text(self.tsv());
                ui.close();
            }
        };
        response.context_menu(menu);
        egui::Popup::from_toggle_button_response(&response)
            .id(response.id.with("series-stats"))
            .show(menu);
        if !self
            .series
            .iter()
            .any(|(_, h)| self.samples(*h).next().is_some())
        {
            ui.painter().with_clip_rect(rect).text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                tr("Нет замеров"),
                egui::TextStyle::Small.resolve(ui.style()),
                ui.visuals().weak_text_color(),
            );
        }
        if let Some(p) = response.hover_pos()
            && rect.is_positive()
            && !egui::Popup::is_any_open(ui.ctx())
        {
            let target = self.span * (1.0 - ((p.x - rect.left()) / rect.width()).clamp(0.0, 1.0));
            let mut tooltip = vec![if target < 0.5 {
                if self.at.elapsed().as_secs() > 7 {
                    tr("Конец снимка").into()
                } else {
                    tr("Сейчас").into()
                }
            } else {
                fmt_tr("{0} с назад", &[format!("{target:.0}")])
            }];
            let pen = ui.painter().with_clip_rect(rect);
            pen.vline(
                p.x,
                rect.y_range(),
                Stroke::new(
                    1.0_f32,
                    if palette.contrast {
                        palette.ink
                    } else {
                        ui.visuals().weak_text_color().gamma_multiply(0.68)
                    },
                ),
            );
            let range = self.range();
            for (idx, (series, history)) in self.series.iter().enumerate() {
                let nearest = history.and_then(|h| {
                    let mut window = h.iter().filter(|(t, _)| self.visible(*t)).peekable();
                    let tolerance = 0.5 * self.span / rect.width();
                    if target > self.age(window.peek()?.0) + tolerance
                        || target + tolerance < self.age(window.clone().last()?.0)
                    {
                        return None;
                    }
                    window.min_by(|(a, _), (b, _)| {
                        (self.age(*a) - target)
                            .abs()
                            .total_cmp(&(self.age(*b) - target).abs())
                    })
                });
                let value = nearest
                    .filter(|(t, _)| (self.age(*t) - target).abs() < 3.0)
                    .and_then(|(_, v)| v.filter(|v| v.is_finite()));
                if let (Some(v), Some((at, _))) = (value, nearest) {
                    let point = egui::pos2(
                        rect.right() - rect.width() * self.age(*at) / self.span,
                        rect.bottom() - rect.height() * Self::normalized(v, range),
                    );
                    pen.circle(
                        point,
                        3.,
                        self.theme.base,
                        Stroke::new(
                            1.5_f32,
                            if idx == 0 {
                                self.theme.line
                            } else {
                                self.theme.secondary
                            },
                        ),
                    );
                }
                tooltip.push(format!("{}   {}", series.label, series.unit.format(value)));
            }
            response.on_hover_text(tooltip.join("\n"));
        }
    }
    pub fn paint(&self, ui: &Ui, rect: Rect) {
        if !rect.is_positive() || !ui.is_rect_visible(rect) {
            return;
        }
        let painter = ui.painter().with_clip_rect(rect);
        let range = self.range();
        painter.rect_filled(rect, 0.0, self.theme.base);
        if self.grid {
            for i in 1..12 {
                let x = rect.left() + rect.width() * i as f32 / 12.0;
                painter.vline(x, rect.y_range(), Stroke::new(0.6_f32, self.theme.grid));
            }
            for i in 1..5 {
                let y = rect.top() + rect.height() * i as f32 / 5.0;
                painter.hline(rect.x_range(), y, Stroke::new(0.6_f32, self.theme.grid));
            }
        }
        if range.0 < 0. && range.1 > 0. {
            painter.hline(
                rect.x_range(),
                rect.bottom() - rect.height() * Self::normalized(0., range),
                Stroke::new(1.0_f32, self.theme.border),
            );
        }
        for (index, (_, h)) in self.series.iter().enumerate() {
            let Some(history) = h else { continue };
            let color = if index == 0 {
                self.theme.line
            } else {
                self.theme.secondary
            };
            let mut previous: Option<(Pos2, Instant)> = None;
            for &(at, value) in *history {
                let age = self.age(at);
                if !self.visible(at) {
                    continue;
                }
                let Some(v) = value.filter(|v| v.is_finite()) else {
                    previous = None;
                    continue;
                };
                let p = egui::pos2(
                    rect.right() - rect.width() * age / self.span,
                    rect.bottom() - rect.height() * Self::normalized(v, range),
                );
                if let Some((prev, time)) = previous
                    && at.saturating_duration_since(time).as_secs_f32() <= 8.0
                {
                    if index == 0 && self.theme.fill != Color32::TRANSPARENT {
                        painter.add(egui::Shape::convex_polygon(
                            vec![
                                prev,
                                p,
                                egui::pos2(p.x, rect.bottom()),
                                egui::pos2(prev.x, rect.bottom()),
                            ],
                            self.theme.fill,
                            Stroke::NONE,
                        ));
                    }
                    if index == 0 {
                        painter.line_segment([prev, p], Stroke::new(1.45_f32, color));
                    } else {
                        painter.extend(egui::Shape::dashed_line(
                            &[prev, p],
                            Stroke::new(1.5_f32, color),
                            4.0,
                            2.0,
                        ));
                    }
                } else {
                    painter.circle_filled(p, 1.25, color);
                }
                previous = Some((p, at));
            }
        }
        painter.rect_stroke(
            rect,
            0.0,
            Stroke::new(1.0_f32, self.theme.border),
            StrokeKind::Inside,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exported_window_and_statistics_ignore_future_old_and_missing_values() {
        use std::time::Duration;
        let at = Instant::now();
        let h = History::from([
            (at - Duration::from_secs(90), Some(90.)),
            (at - Duration::from_secs(3), Some(-3.)),
            (at - Duration::from_secs(2), None),
            (at, Some(7.)),
            (at + Duration::from_secs(1), Some(800.)),
        ]);
        let s = Series {
            key: "temp".into(),
            label: "t\t1".into(),
            unit: Unit::Celsius,
            limit: None,
            value: Some(7.),
        };
        let c = Chart {
            series: vec![(&s, Some(&h))],
            at,
            span: 30.,
            theme: Theme::for_resource(tm_windows::performance::Kind::Cpu, true),
            grid: true,
        };
        assert_eq!(c.range(), (-5., 10.));
        let text = c.statistics();
        assert!(text.contains("сред. 2,0 °C") && text.contains("замеров: 2"));
        let tsv = c.tsv();
        assert_eq!(tsv.lines().count(), 4);
        assert!(tsv.contains("2,000\tt 1\t\t°C"));
        assert!(tsv.contains("0,000\tt 1\t7\t°C"));
    }
    #[test]
    fn long_caption_leaves_the_entire_axis_in_a_narrow_chart() {
        let ctx = egui::Context::default();
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(178., 120.),
                )),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let edge = ui.available_rect_before_wrap().right();
                    let mut caption = None;
                    let bound = axis_header(ui, "125,5 МБ/с", |ui| {
                        caption = Some(
                            ui.add(
                                egui::Label::new(
                                    "Чтение из файла подкачки / Запись в файл подкачки",
                                )
                                .truncate(),
                            )
                            .rect,
                        );
                    });
                    assert!(
                        caption.unwrap().right() + 2. <= bound.rect.left()
                            && bound.rect.right() <= edge + 0.5
                    );
                    assert!(bound.rect.width() > 40.);
                });
            },
        );
    }
    #[test]
    fn graph_scale_respects_fixed_limits_and_rounds_up_rates() {
        assert_eq!(scale(Unit::Percent, Some(100.0), [12.0].into_iter()), 100.0);
        assert_eq!(
            scale(Unit::BitsPerSecond, None, [1200.0, 4300.0].into_iter()),
            5000.0
        );
        assert_eq!(scale(Unit::Bytes, None, std::iter::empty()), 1.0);
    }
}
