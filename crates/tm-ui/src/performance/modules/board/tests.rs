use super::*;
use egui::{
    CentralPanel, Context, Event, Pos2, RawInput,
    accesskit::{Action, ActionRequest, Role},
};

#[test]
fn schematics_keep_the_cpu_between_banks_and_compact_slots_fit_the_panel() {
    for width in [150., 300., 520., 850.] {
        for n in [1, 2, 4, 8] {
            let l = Layout::new(width, n, 65., 19., 16.);
            let bounds = Rect::from_min_size(Pos2::ZERO, l.size);
            assert_eq!(l.slots.len(), n);
            for (i, cell) in l.slots.iter().enumerate() {
                assert!(cell.height() >= 40. && bounds.contains_rect(*cell));
                assert!(l.slots[..i].iter().all(|r| !r.intersects(*cell)));
            }
            if let Some(cpu) = l.cpu {
                assert!(bounds.contains_rect(cpu) && l.slots.iter().all(|r| !r.intersects(cpu)));
                assert_eq!(
                    l.slots.iter().filter(|r| r.right() < cpu.left()).count(),
                    if n > 4 { n / 2 } else { 0 }
                );
            } else {
                assert!(l.columns <= 2);
            }
            if width == 850. {
                assert!(l.cpu.is_some());
            }
            if width == 150. && n > 1 {
                assert!(l.cpu.is_none() && l.columns == 1);
            }
        }
    }
}

fn key(k: Key) -> Event {
    Event::Key {
        key: k,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }
}

#[test]
fn pointer_and_arrows_follow_the_actual_handle_even_when_the_page_or_layout_changes() {
    let ctx = Context::default();
    let all: Vec<_> = (0..11)
        .map(|i| Dimm {
            handle: 70 + 2 * i,
            locator: format!("DIMM {i}"),
            empty: i == 7,
            ..Default::default()
        })
        .collect();
    let mut idx = 0;
    let mut frame = |width, events| {
        let mut hit = None;
        let _ = ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 700.))),
                events,
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    let root = ui.make_persistent_id("memory-slot-map");
                    if let Some(i) = show(ui, &all, idx) {
                        idx = i;
                    }
                    hit = ctx
                        .read_response(root.with(all[7].handle))
                        .map(|r| r.rect.center());
                });
            },
        );
        (idx, hit)
    };
    let p = frame(920., vec![]).1.unwrap();
    let mouse = |pressed| {
        vec![
            Event::PointerMoved(p),
            Event::PointerButton {
                pos: p,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            },
        ]
    };
    frame(920., mouse(true));
    assert_eq!(frame(920., mouse(false)).0, 7);
    assert_eq!(frame(920., vec![key(Key::ArrowRight)]).0, 8);
    frame(155., vec![]);
    assert_eq!(frame(155., vec![key(Key::ArrowDown)]).0, 9);
    assert_eq!(frame(155., vec![key(Key::Home)]).0, 0);
    frame(155., vec![]);
    assert_eq!(frame(155., vec![key(Key::End)]).0, 10);
}

#[test]
fn screen_reader_selection_distinguishes_empty_from_unknown_capacity_in_both_themes() {
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        let ctx = Context::default();
        tm_fluent::SystemLook::default().install(&ctx);
        ctx.set_theme(theme);
        ctx.enable_accesskit();
        let all = [
            Dimm {
                handle: 17,
                locator: "A1".into(),
                empty: true,
                ..Default::default()
            },
            Dimm {
                handle: 74,
                locator: "A2".into(),
                ..Default::default()
            },
        ];
        let mut selected = 0;
        let mut frame = |events| {
            let out = ctx.run(
                RawInput {
                    events,
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(280., 310.))),
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().show(ctx, |ui| {
                        if let Some(i) = show(ui, &all, selected) {
                            selected = i;
                        }
                    });
                },
            );
            (
                selected,
                out.platform_output.accesskit_update.unwrap().nodes,
            )
        };
        let (_, nodes) = frame(vec![]);
        let radio = |n: &egui::accesskit::Node| n.role() == Role::RadioButton;
        assert!(
            nodes
                .iter()
                .any(|(_, n)| radio(n) && n.label() == Some("Слот 1: A1 · Пусто"))
        );
        let id = nodes
            .iter()
            .find(|(_, n)| radio(n) && n.label() == Some("Слот 2: A2 · Занят · ёмкость неизвестна"))
            .unwrap()
            .0;
        let (chosen, nodes) = frame(vec![Event::AccessKitActionRequest(ActionRequest {
            target: id,
            action: Action::Click,
            data: None,
        })]);
        assert_eq!(all[chosen].handle, 74);
        let checked: Vec<_> = nodes
            .iter()
            .filter(|(_, n)| radio(n) && n.toggled() == Some(egui::accesskit::Toggled::True))
            .map(|(target, _)| *target)
            .collect();
        assert_eq!(checked, [id]);
    }
}
