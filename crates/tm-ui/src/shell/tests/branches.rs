use super::*;
use egui::accesskit::{Action as AccessibleAction, ActionRequest, Node, NodeId, Role};
use rows::tests::record;

fn frame(
    ctx: &Context,
    s: &mut Shell,
    rows: &[Record],
    generation: u64,
    events: Vec<Event>,
) -> Vec<(NodeId, Node)> {
    ctx.begin_pass(geometry_input(1., events));
    let actions = s.show(ctx, rows, generation, Default::default(), |_, _, _| ());
    assert!(
        actions.is_empty(),
        "browsing a branch only changes the view"
    );
    ctx.end_pass()
        .platform_output
        .accesskit_update
        .unwrap()
        .nodes
}

fn button(nodes: &[(NodeId, Node)], label: &str) -> (NodeId, bool) {
    nodes
        .iter()
        .find(|(_, n)| n.role() == Role::Button && n.label() == Some(label))
        .map(|(id, n)| (*id, n.is_disabled()))
        .unwrap_or_else(|| panic!("missing button: {label}"))
}

fn click(id: NodeId) -> Event {
    Event::AccessKitActionRequest(ActionRequest {
        action: AccessibleAction::Click,
        target: id,
        data: None,
    })
}

#[test]
fn open_search_and_leave_a_process_branch_without_losing_the_search() {
    let ctx = geometry_context(false);
    ctx.enable_accesskit();
    let mut s = Shell::default();
    let mut rs = [
        record(301, 10, 0),
        record(302, 20, 301),
        record(303, 30, 302),
        record(304, 40, 0),
    ];
    rs[2].name = "worker.exe".into();
    rs[3].name = "worker.exe".into();
    let draw = |s: &mut Shell, events| frame(&ctx, s, &rs, 1, events);
    s.query = "pid:301".into();
    s.details.only_pins(true);
    s.details.set_filter(rows::QuickFilter::Windows);
    let nodes = draw(&mut s, vec![]);
    assert!(button(&nodes, "Ветка").1);
    draw(&mut s, vec![key(Key::ArrowDown, Modifiers::NONE)]);
    assert_eq!(s.selected, Some(rs[0].key));
    draw(&mut s, vec![key(Key::T, Modifiers::CTRL)]);
    assert_eq!(
        (s.page, s.query.as_str(), s.selected),
        (Page::Details, "", Some(rs[0].key))
    );
    assert_eq!(s.details.listing(&rs, 1, "", true).matched, 3);
    draw(&mut s, vec![key(Key::F, Modifiers::CTRL)]);
    draw(&mut s, vec![Event::Text("name:worker".into())]);
    let nodes = draw(&mut s, vec![]);
    let scoped = s.details.listing(&rs, 1, &s.query, true);
    assert_eq!(
        (scoped.matched, scoped.total, scoped.position(rs[2].key)),
        (1, 3, Some(0))
    );
    draw(&mut s, vec![click(button(&nodes, "Выйти из ветки").0)]);
    assert!(s.details.branch.is_none());
    assert_eq!(s.query, "name:worker");
    assert_eq!(s.details.listing(&rs, 1, &s.query, true).matched, 2);
    draw(&mut s, vec![key(Key::ArrowLeft, Modifiers::ALT)]);
    assert_eq!((s.page, s.query.as_str()), (Page::Processes, "pid:301"));
}

#[test]
fn branch_button_tracks_the_instance_and_the_shortcut_respects_text_focus() {
    let ctx = geometry_context(true);
    ctx.enable_accesskit();
    let mut s = Shell::default();
    let mut rs = [record(201, 10, 0), record(202, 20, 201), record(203, 30, 0)];
    s.select_process(rs[0].key);
    frame(&ctx, &mut s, &rs, 1, vec![key(Key::F, Modifiers::CTRL)]);
    let nodes = frame(&ctx, &mut s, &rs, 1, vec![key(Key::T, Modifiers::CTRL)]);
    assert!(s.details.branch.is_none());
    let (id, disabled) = button(&nodes, "Ветка");
    assert!(!disabled);
    frame(&ctx, &mut s, &rs, 1, vec![click(id)]);
    assert_eq!(s.details.branch.as_ref().unwrap().key, rs[0].key);
    rs[0].key.created_at = Some(99);
    let nodes = frame(&ctx, &mut s, &rs, 2, vec![]);
    assert!(
        nodes.iter().any(|(_, n)| n.label().or(n.value())
            == Some("Исходного процесса больше нет в текущем снимке."))
    );
    assert!(button(&nodes, "Ветка").1);
    // A direct route from the command palette or the snapshots page must still work.
    s.select_process(rs[2].key);
    let l = s.details.listing(&rs, 2, "", true);
    assert_eq!((l.total, l.matched), (3, 3));
    assert!(l.position(rs[2].key).is_some());
}
