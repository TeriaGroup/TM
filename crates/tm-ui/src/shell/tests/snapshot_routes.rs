use super::*;
use egui::accesskit::{Action as AccessAction, ActionData, ActionRequest, Role};
use tm_windows::performance::{Kind, Resource};

#[test]
fn palette_checks_process_lifetime_on_execution_and_accepts_exact_pid_search() {
    let ctx = geometry_context(true);
    let mut s = Shell::default();
    let records = [
        rows::tests::record(123, 1, 0),
        rows::tests::record(1234, 5, 0),
    ];
    let draw = |s: &mut Shell, rs: &[Record], generation, events| {
        ctx.begin_pass(geometry_input(1., events));
        s.show(&ctx, rs, generation, Default::default(), |_, _, _| {});
        let _ = ctx.end_pass();
    };
    draw(&mut s, &records, 1, vec![key(Key::K, Modifiers::CTRL)]);
    draw(&mut s, &records, 1, vec![Event::Text("PID:123".into())]);
    let replaced = [rows::tests::record(123, 2, 0), records[1].clone()];
    draw(&mut s, &replaced, 2, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(s.page, Page::Processes);
    assert!(s.notice.as_deref().unwrap().contains("PID 123"));
    draw(&mut s, &replaced, 2, vec![]);
    draw(&mut s, &replaced, 2, vec![key(Key::K, Modifiers::CTRL)]);
    draw(&mut s, &replaced, 2, vec![Event::Text("123".into())]);
    draw(&mut s, &replaced, 2, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!((s.page, s.selected), (Page::Details, Some(replaced[0].key)));
}
#[test]
fn process_scope_virtualizes_rows_and_page_down_reveals_the_keyboard_choice() {
    let ctx = geometry_context(false);
    ctx.enable_accesskit();
    let mut s = Shell {
        page: Page::Services,
        ..Default::default()
    };
    let rs: Vec<_> = (100..1100)
        .map(|pid| rows::tests::record(pid, 7, 1))
        .collect();
    let draw = |s: &mut Shell, events| {
        ctx.begin_pass(geometry_input(1., events));
        s.show(&ctx, &rs, 1, Default::default(), |_, _, _| {});
        ctx.end_pass()
            .platform_output
            .accesskit_update
            .unwrap()
            .nodes
    };
    let nodes = draw(&mut s, vec![key(Key::K, Modifiers::CTRL)]);
    let id = nodes
        .iter()
        .find(|(_, n)| n.role() == Role::Tab && n.label() == Some("Процессы"))
        .unwrap()
        .0;
    draw(
        &mut s,
        vec![Event::AccessKitActionRequest(ActionRequest {
            action: AccessAction::Click,
            target: id,
            data: None,
        })],
    );
    let nodes = draw(&mut s, vec![]);
    let rows = nodes
        .iter()
        .filter(|(_, n)| {
            n.role() == Role::Button && n.label().is_some_and(|s| s.contains(" · PID "))
        })
        .count();
    assert!((2..30).contains(&rows), "{rows} process rows materialized");
    for _ in 0..4 {
        draw(&mut s, vec![key(Key::PageDown, Modifiers::NONE)]);
    }
    let nodes = draw(&mut s, vec![]);
    let visible = nodes
        .iter()
        .filter_map(|(_, n)| n.label()?.split(" · PID ").nth(1)?.parse::<u32>().ok())
        .collect::<Vec<_>>();
    assert!(visible.first().is_some_and(|&pid| pid > 110), "{visible:?}");
    draw(&mut s, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(s.page, Page::Details);
    assert!(visible.contains(&s.selected.unwrap().pid));
}
#[test]
fn sidebar_links_only_address_discovered_devices_and_keep_old_page_shortcuts() {
    let ctx = geometry_context(true);
    ctx.enable_accesskit();
    let mut s = Shell::default();
    let cpu = Resource {
        key: "cpu-instance".into(),
        kind: Kind::Cpu,
        title: "ЦП".into(),
        model: String::new(),
        disk_index: None,
        diagnostics: Default::default(),
        series: vec![],
        details: vec![],
        composition: vec![],
    };
    s.set_devices(&[cpu]);
    let draw = |s: &mut Shell, events| {
        ctx.begin_pass(geometry_input(1., events));
        let actions = s.show(&ctx, &[], 1, Totals::default(), |_, _, _| {});
        (
            actions,
            ctx.end_pass()
                .platform_output
                .accesskit_update
                .unwrap()
                .nodes,
        )
    };
    let (_, nodes) = draw(&mut s, vec![key(Key::Num9, Modifiers::ALT)]);
    assert_eq!(s.page, Page::Snapshots);
    assert_eq!(Page::from_slot(7), Some(Page::Settings));
    let cpu = nodes
        .iter()
        .find(|(_, n)| n.label() == Some("ЦП: —. Открыть обзор устройства"))
        .unwrap()
        .0;
    assert!(
        nodes.iter().any(
            |(_, n)| n.label() == Some("Память: —. Открыть обзор устройства") && n.is_disabled()
        )
    );
    let (a, _) = draw(
        &mut s,
        vec![Event::AccessKitActionRequest(ActionRequest {
            action: AccessAction::Click,
            target: cpu,
            data: None,
        })],
    );
    assert!(matches!(&a[..],[Action::Hardware(key,Destination::Overview)] if key=="cpu-instance"));
    draw(&mut s, vec![key(Key::Num8, Modifiers::ALT)]);
    assert_eq!(s.page, Page::Settings);
}
#[test]
fn accessible_value_restricts_search_to_the_active_layer_and_updates_filtered_results() {
    let ctx = geometry_context(false);
    ctx.enable_accesskit();
    let mut s = Shell {
        page: Page::Services,
        ..Default::default()
    };
    let mut rs = vec![rows::tests::record(704, 1, 0)];
    rs[0].display_name = "Плеер 音".into();
    let draw = |s: &mut Shell, events| {
        ctx.begin_pass(geometry_input(1., events));
        s.show(&ctx, &rs, 1, Default::default(), |_, _, _| {});
        ctx.end_pass()
            .platform_output
            .accesskit_update
            .unwrap()
            .nodes
    };
    let nodes = draw(&mut s, vec![]);
    let page = nodes
        .iter()
        .find(|(_, n)| n.role() == Role::TextInput && n.label() == Some("Поиск служб"))
        .unwrap()
        .0;
    let value = |target, v: &str| {
        Event::AccessKitActionRequest(ActionRequest {
            action: AccessAction::SetValue,
            target,
            data: Some(ActionData::Value(v.into())),
        })
    };
    draw(&mut s, vec![value(page, "α\r\nβ")]);
    assert_eq!(s.query, "α β");
    let nodes = draw(&mut s, vec![key(Key::K, Modifiers::CTRL)]);
    let modal = nodes
        .iter()
        .find(|(_, n)| n.role() == Role::TextInput && n.label() == Some("Поиск в палитре команд"))
        .unwrap()
        .0;
    let nodes = draw(&mut s, vec![value(page, "фон"), value(modal, "ПЛЕЕР 音")]);
    assert_eq!(s.query, "α β");
    assert!(
        nodes
            .iter()
            .any(|(_, n)| n.label().is_some_and(|v| v.contains(" · PID 704")))
    );
    draw(&mut s, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(s.selected, Some(rs[0].key));
}
