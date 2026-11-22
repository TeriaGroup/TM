use super::*;
use egui::{Event, FullOutput, PointerButton, Pos2};
use std::time::Duration;
#[test]
fn freeze_holds_card_and_chart_while_live_samples_keep_arriving() {
    let mut p = devices::tests::fixture();
    let ctx = egui::Context::default();
    crate::fonts(&ctx);
    let mut now = 0.;
    let mut frame = |p: &mut Performance, events| {
        now += 0.14;
        ctx.begin_pass(egui::RawInput {
            time: Some(now),
            events,
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1050., 640.))),
            ..Default::default()
        });
        egui::CentralPanel::default().show(&ctx, |ui| p.show(ui));
        ctx.end_pass()
    };
    let point = |out: &FullOutput, text: &str| {
        out.shapes
            .iter()
            .rev()
            .find_map(|s| {
                if let egui::Shape::Text(t) = &s.shape
                    && t.galley.job.text == text
                {
                    Some(t.galley.rect.translate(t.pos.to_vec2()).center())
                } else {
                    None
                }
            })
            .unwrap_or_else(|| panic!("missing: {text}"))
    };
    let mut click = |p: &mut Performance, label| {
        let out = frame(p, vec![]);
        let pos = point(&out, label);
        for pressed in [true, false] {
            frame(
                p,
                vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
    };
    click(&mut p, "Вид");
    click(&mut p, "Зафиксировать снимок");
    let t = p.latest.as_ref().unwrap().at;
    let mut next = p.latest.clone().unwrap();
    next.at += Duration::from_secs(2);
    next.resources[0].series[0].value = Some(78.);
    p.ingest(next);
    assert_eq!(p.frozen.as_ref().unwrap().0.at, t);
    assert_eq!(p.frozen.as_ref().unwrap().1["cpu"]["total"].len(), 1);
    assert_eq!(p.history["cpu"]["total"].len(), 2);
    frame(
        &mut p,
        vec![Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    let out = frame(&mut p, vec![]);
    let pos = point(&out, "Вернуться к текущим");
    for pressed in [true, false] {
        frame(
            &mut p,
            vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
    assert!(p.frozen.is_none());
}
