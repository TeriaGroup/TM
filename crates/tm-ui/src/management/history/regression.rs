use super::*;
use egui::{
    CentralPanel, Context, Event, FullOutput, Key, Modifiers, PointerButton, Pos2, RawInput, Rect,
    Shape, vec2,
};
use tm_windows::management::network_history::{Report, Traffic};
fn history() -> History {
    let mut h = History {
        show_system: true,
        ..Default::default()
    };
    h.network_result(Ok(Report {
        profiles: 1,
        warnings: vec![],
        rows: ["First App", "Second App"]
            .into_iter()
            .map(|s| Traffic {
                id: s.into(),
                name: s.into(),
                received: 48000,
                sent: 1000,
            })
            .collect(),
    }));
    h
}
fn frame(ctx: &Context, h: &mut History, events: Vec<Event>, query: &str) -> FullOutput {
    ctx.begin_pass(RawInput {
        events,
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900., 550.))),
        ..Default::default()
    });
    CentralPanel::default().show(ctx, |ui| h.show(ui, query));
    ctx.end_pass()
}
fn text(out: &FullOutput, label: &str) -> Option<Rect> {
    out.shapes.iter().find_map(|s| {
        if let Shape::Text(t) = &s.shape
            && t.galley.job.text == label
        {
            Some(t.galley.rect.translate(t.pos.to_vec2()))
        } else {
            None
        }
    })
}
fn press(k: Key) -> Event {
    Event::Key {
        key: k,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }
}
#[test]
fn keyboard_selection_advances_in_network_history_instead_of_resetting_each_frame() {
    let ctx = Context::default();
    let mut h = history();
    let color = egui::Color32::from_rgb(28, 94, 106);
    ctx.all_styles_mut(|s| s.visuals.selection.bg_fill = color);
    frame(&ctx, &mut h, vec![], "");
    let out = frame(&ctx, &mut h, vec![], "");
    let p = text(&out, "First App").unwrap().center();
    for down in [true, false] {
        frame(
            &ctx,
            &mut h,
            vec![
                Event::PointerMoved(p),
                Event::PointerButton {
                    pos: p,
                    button: PointerButton::Primary,
                    pressed: down,
                    modifiers: Modifiers::NONE,
                },
            ],
            "",
        );
    }
    frame(&ctx, &mut h, vec![press(Key::ArrowDown)], "");
    let result = frame(&ctx, &mut h, vec![], "");
    let second = text(&result, "Second App").unwrap().center();
    assert!(
        result
            .shapes
            .iter()
            .any(|s| matches!(&s.shape,Shape::Rect(r) if r.rect.contains(second)&&r.fill==color)),
        "no selection on second row"
    );
}
#[test]
fn filter_without_network_matches_explains_the_empty_table() {
    let ctx = Context::default();
    let mut h = history();
    let out = frame(&ctx, &mut h, vec![], "no match");
    assert!(text(&out, "Нет совпадений в сетевой статистике.").is_some());
}
#[test]
fn escape_dismisses_the_clear_history_confirmation_without_clearing() {
    let ctx = Context::default();
    let mut h = History {
        reset: true,
        requested: Some(std::time::Instant::now()),
        ..Default::default()
    };
    frame(&ctx, &mut h, vec![], "");
    frame(&ctx, &mut h, vec![], "");
    frame(&ctx, &mut h, vec![press(Key::Escape)], "");
    assert!(!h.reset);
}
#[test]
fn refreshing_network_history_keeps_the_last_report_until_the_reply() {
    let mut h = history();
    h.refresh();
    assert!(h.network_report.is_some());
    assert!(!h.loading_network);
}
