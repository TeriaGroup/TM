use super::*;
use eframe::egui::{
    CentralPanel, Context, Event, OutputCommand, Pos2, RawInput, Rect,
    accesskit::{Action, ActionRequest, Role},
};
use tm_windows::performance::Kind;

#[test]
fn choosing_an_empty_socket_and_reordering_firmware_rows_keeps_copy_on_its_handle() {
    let installed = Dimm {
        handle: 52,
        locator: "B2".into(),
        maker: "Kingston".into(),
        part: "Test RAM".into(),
        capacity: Some(32 << 30),
        configured: Some(4800),
        ..Default::default()
    };
    let empty = Dimm {
        handle: 21,
        locator: "A1".into(),
        empty: true,
        ..Default::default()
    };
    let mut r = Resource {
        key: "ram".into(),
        title: "Память".into(),
        kind: Kind::Memory,
        model: String::new(),
        disk_index: None,
        diagnostics: Default::default(),
        series: vec![],
        details: vec![],
        composition: vec![],
    };
    r.diagnostics.modules = vec![empty.clone(), installed.clone()].into();
    let ctx = Context::default();
    ctx.enable_accesskit();
    let mut view = Modules::default();
    let draw = |view: &mut Modules, r: &Resource, width, events| {
        ctx.run(
            RawInput {
                events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(width, 1300.))),
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().show(ctx, |ui| view.show(ui, r));
            },
        )
    };
    let click = |out: &egui::FullOutput, name| {
        let target = out
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .find(|(_, n)| n.label() == Some(name))
            .unwrap_or_else(|| panic!("missing {name}"))
            .0;
        Event::AccessKitActionRequest(ActionRequest {
            target,
            action: Action::Click,
            data: None,
        })
    };
    let _ = draw(&mut view, &r, 880., vec![]);
    let full = draw(&mut view, &r, 880., vec![]);
    assert_eq!(view.selected, Some(installed.handle));
    let event = click(&full, "Слот 1: A1 · Пусто");
    draw(&mut view, &r, 880., vec![event]);
    assert_eq!(view.selected, Some(empty.handle));
    let no_slots = Resource {
        diagnostics: Default::default(),
        ..r.clone()
    };
    draw(&mut view, &no_slots, 280., vec![]);
    assert_eq!(view.selected, Some(empty.handle));
    r.diagnostics.modules = vec![installed, empty.clone()].into();
    let frame = draw(&mut view, &r, 280., vec![]);
    let nodes = &frame
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes;
    assert!(
        nodes.iter().any(
            |(_, n)| n.value() == Some("Свободный слот") || n.label() == Some("Свободный слот")
        )
    );
    let copied = draw(&mut view, &r, 280., vec![click(&frame, "Копировать слоты")]);
    let text = copied
        .platform_output
        .commands
        .iter()
        .find_map(|c| {
            if let OutputCommand::CopyText(s) = c {
                Some(s)
            } else {
                None
            }
        })
        .unwrap();
    assert!(
        text.contains("Слот\tA1")
            && text.contains("Состояние\tПусто")
            && !text.contains("Test RAM")
            && !text.contains("SPD")
    );
    assert_eq!(view.selected, Some(empty.handle));
    let combo = nodes
        .iter()
        .find(|(_, n)| n.role() == Role::ComboBox)
        .unwrap()
        .0;
    let menu = draw(
        &mut view,
        &r,
        280.,
        vec![Event::AccessKitActionRequest(ActionRequest {
            target: combo,
            action: Action::Click,
            data: None,
        })],
    );
    draw(&mut view, &r, 280., vec![click(&menu, "1 · B2 · 32,0 ГиБ")]);
    assert_eq!(view.selected, Some(52));
    assert!(view.report(&r).contains("Настроенная скорость\t4800 МТ/с"));
}
