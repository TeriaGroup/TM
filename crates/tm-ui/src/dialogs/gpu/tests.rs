use super::*;
use eframe::egui::{
    self,
    accesskit::{Action, ActionRequest, Node, NodeId},
};
use gpu::{AdapterId, Card};

type Nodes = Vec<(NodeId, Node)>;
fn draw(view: &mut View, ctx: &egui::Context, click: Option<NodeId>) -> (Choice, Nodes) {
    let mut choice = Choice::Keep;
    let out = ctx.run(
        egui::RawInput {
            events: click
                .into_iter()
                .map(|target| {
                    egui::Event::AccessKitActionRequest(ActionRequest {
                        target,
                        action: Action::Click,
                        data: None,
                    })
                })
                .collect(),
            ..Default::default()
        },
        |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| choice = view.show(ui));
        },
    );
    (choice, out.platform_output.accesskit_update.unwrap().nodes)
}
fn control<'a>(nodes: &'a Nodes, label: &str) -> (NodeId, &'a Node) {
    let (id, n) = nodes
        .iter()
        .find(|(_, n)| n.label() == Some(label))
        .unwrap_or_else(|| panic!("no {label}"));
    (*id, n)
}
#[test]
fn named_card_apply_and_reset_use_the_app_not_a_display_index_or_previous_draft() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let amd = AdapterId::parse("1002&13C0&170C1565").unwrap();
    let nvidia = AdapterId::parse("10DE&2C02&53101462").unwrap();
    let p = Profile {
        process: ProcessKey {
            pid: 2412,
            created_at: Some(3),
        },
        application: r"C:\Apps\editor.exe".into(),
        current: Preference::PowerSaving,
        specific_supported: true,
        cards: vec![
            Card {
                index: 0,
                name: "GeForce".into(),
                id: nvidia,
            },
            Card {
                index: 1,
                name: "Radeon".into(),
                id: amd,
            },
        ],
    };
    let mut view = View::new(p.clone(), false);
    let (_, nodes) = draw(&mut view, &ctx, None);
    assert!(control(&nodes, "Применить").1.is_disabled());
    let (choose, _) = control(&nodes, "GPU 1 · Radeon");
    let (_, nodes) = draw(&mut view, &ctx, Some(choose));
    assert!(!control(&nodes, "Применить").1.is_disabled());
    let (apply, _) = draw(&mut view, &ctx, Some(control(&nodes, "Применить").0));
    assert!(
        matches!(apply,Choice::Gpu(Request::Apply(before,Preference::Specific(id))) if id==amd && before.process==p.process && before.current==Preference::PowerSaving)
    );
    let mut unplugged = p;
    unplugged.current = Preference::Specific(amd);
    unplugged.cards.pop();
    let mut view = View::new(unplugged, false);
    let (_, nodes) = draw(&mut view, &ctx, None);
    assert!(
        nodes
            .iter()
            .all(|(_, n)| n.label() != Some("GPU 0 · GeForce"))
    );
    let (_, nodes) = draw(&mut view, &ctx, Some(control(&nodes, "Выбор Windows").0));
    let (apply, _) = draw(&mut view, &ctx, Some(control(&nodes, "Применить").0));
    assert!(matches!(
        apply,
        Choice::Gpu(Request::Apply(_, Preference::System))
    ));
}
