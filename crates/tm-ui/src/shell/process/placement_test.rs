use super::*;
use eframe::egui::accesskit::{Action as UiAction, ActionRequest};

#[test]
fn both_process_views_route_placement_actions_to_one_identified_process() {
    let r = super::super::rows::tests::record(21457, 123, 0);
    let ctx = Context::default();
    ctx.enable_accesskit();
    let draw = |r: &Record, details, count, events| {
        let mut actions = vec![];
        let out = ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(640., 730.))),
                events,
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    context(ui, r, count, details, &mut actions, &mut None, &mut false)
                });
            },
        );
        (actions, out.platform_output.accesskit_update.unwrap().nodes)
    };
    for details in [false, true] {
        for label in [
            "Привязка к ядрам…",
            "Потоки процесса…",
            "Предпочитаемый GPU…",
        ] {
            let (_, nodes) = draw(&r, details, 1, vec![]);
            let (id, n) = nodes
                .iter()
                .find(|(_, n)| n.label() == Some(label))
                .unwrap();
            assert!(!n.is_disabled());
            let (actions, _) = draw(
                &r,
                details,
                1,
                vec![Event::AccessKitActionRequest(ActionRequest {
                    action: UiAction::Click,
                    target: *id,
                    data: None,
                })],
            );
            assert!(match actions.as_slice() {
                [Action::Threads(p)] => label == "Потоки процесса…" && *p == r.key,
                [Action::Affinity(p)] => label == "Привязка к ядрам…" && *p == r.key,
                [Action::GpuPreference(p)] => label == "Предпочитаемый GPU…" && *p == r.key,
                _ => false,
            });
        }
    }
    let mut observed = r.clone();
    observed.observed_only = true;
    for (row, count) in [(&r, 3), (&observed, 1)] {
        let (_, nodes) = draw(row, false, count, vec![]);
        for label in [
            "Привязка к ядрам…",
            "Потоки процесса…",
            "Предпочитаемый GPU…",
        ] {
            assert!(
                nodes
                    .iter()
                    .any(|(_, n)| n.label() == Some(label) && n.is_disabled())
            );
        }
    }
}
