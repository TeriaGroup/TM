use eframe::egui::{self, Button, Key, Response, Ui};

pub(super) fn sources(ui: &mut Ui, system: &mut bool) -> [Response; 2] {
    let width = ((ui.available_width() - 10.0) * 0.5).clamp(1.0, 145.0);
    let border = ui.visuals().widgets.noninteractive.bg_stroke;
    let fill = ui.visuals().faint_bg_color;
    let current = *system;
    let responses = egui::Frame::new()
        .inner_margin(3)
        .corner_radius(7)
        .fill(fill)
        .stroke(border)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                [("Журнал диспетчера", false), ("Сеть Windows", true)].map(|(title, value)| {
                    let active = current == value;
                    let response = ui.add_sized(
                        [width, 30.0],
                        Button::selectable(active, title)
                            .truncate()
                            .corner_radius(5),
                    );
                    if active {
                        let c = response.rect.center_bottom() - egui::vec2(0.0, 2.0);
                        ui.painter().line_segment(
                            [c - egui::vec2(8.0, 0.0), c + egui::vec2(8.0, 0.0)],
                            egui::Stroke::new(2.0_f32, ui.visuals().selection.stroke.color),
                        );
                    }
                    if response.clicked() {
                        *system = value;
                    }
                    response.on_hover_text(if value {
                        "Учтённый Windows сетевой трафик за последние 30 дней"
                    } else {
                        "ЦП, диск и сеть по замерам диспетчера"
                    })
                })
            })
            .inner
        })
        .inner;
    if responses.iter().any(|r| r.has_focus()) {
        for (key, index) in [(Key::ArrowLeft, 0), (Key::ArrowRight, 1)] {
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, key)) {
                *system = index == 1;
                responses[index].request_focus();
            }
        }
    }
    responses
}

pub(super) fn range_action(
    ui: &mut Ui,
    range: &str,
    tip: &str,
    command: &str,
    enabled: bool,
    loading: bool,
) -> bool {
    let mut clicked = false;
    let mut button = |ui: &mut Ui| {
        clicked = ui
            .add_enabled(
                enabled,
                Button::new(command).min_size(egui::vec2(80.0, 27.0)),
            )
            .clicked();
        tm_fluent::busy(ui, loading);
    };
    if ui.available_width() >= 365.0 {
        ui.horizontal(|ui| {
            ui.weak(range).on_hover_text(tip);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), button);
        });
    } else {
        ui.horizontal_wrapped(|ui| {
            ui.weak(range).on_hover_text(tip);
            button(ui);
        });
    }
    clicked
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn narrow_source_switcher_supports_arrows_and_activation() {
        let ctx = egui::Context::default();
        let mut source = false;
        let mut frame = |events: Vec<egui::Event>, focus: Option<usize>| {
            let mut result = false;
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(260.0, 180.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let bounds = ui.available_rect_before_wrap();
                        let items = sources(ui, &mut source);
                        if let Some(index) = focus {
                            items[index].request_focus();
                        }
                        assert!(
                            items[0].rect.left() >= bounds.left()
                                && items[1].rect.right() <= bounds.right() + 1.0
                        );
                        assert!(items[0].rect.right() < items[1].rect.left());
                        result = source;
                    });
                },
            );
            result
        };
        let key = |key| {
            vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]
        };
        assert!(!frame(vec![], Some(0)));
        assert!(frame(key(Key::ArrowRight), None));
        assert!(!frame(key(Key::ArrowLeft), None));
        frame(vec![], Some(1));
        assert!(frame(key(Key::Enter), None));
    }
}
