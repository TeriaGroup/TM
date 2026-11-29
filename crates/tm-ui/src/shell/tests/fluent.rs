use super::*;
use tm_windows::performance::{Kind, Resource};

fn frame(shell: &mut Shell, ctx: &Context, events: Vec<Event>) -> Vec<Action> {
    ctx.begin_pass(geometry_input(1., events));
    let a = shell.show(ctx, &[], 1, Totals::default(), |_, _, _| {});
    let _ = ctx.end_pass();
    a
}
#[test]
fn ready_update_explains_the_exit_action_and_keeps_error_controls_separate() {
    let ctx = geometry_context(false);
    ctx.enable_accesskit();
    let mut s = Shell {
        ready_update: Some(semver::Version::new(1, 2, 3)),
        install_update_on_close: true,
        ..Default::default()
    };
    let labels = |s: &mut Shell| {
        ctx.begin_pass(geometry_input(1., vec![]));
        s.show(&ctx, &[], 1, Totals::default(), |_, _, _| {});
        ctx.end_pass()
            .platform_output
            .accesskit_update
            .unwrap()
            .nodes
            .into_iter()
            .filter_map(|(_, n)| n.label().or(n.value()).map(str::to_owned))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let warning = labels(&mut s);
    assert!(warning.contains("Обновление при выходе") && warning.contains("Копировать сообщение"));
    assert!(!warning.contains("Копировать ошибку"));
    s.install_update_on_close = false;
    let info = labels(&mut s);
    assert!(
        info.contains("Обновление готово") && info.contains("Начать установку можно в параметрах")
    );
    s.notice = Some("Не удалось сохранить настройки".into());
    assert!(labels(&mut s).contains("Копировать ошибку"));
    assert!(s.ready_update.is_some());
}
#[test]
fn commands_can_be_cancelled_then_invoked_without_changing_the_process_query() {
    let ctx = geometry_context(false);
    let mut s = Shell {
        query: "steam".into(),
        ..Default::default()
    };
    frame(&mut s, &ctx, vec![]);
    frame(&mut s, &ctx, vec![key(Key::F, Modifiers::CTRL)]);
    frame(&mut s, &ctx, vec![key(Key::K, Modifiers::CTRL)]);
    frame(&mut s, &ctx, vec![Event::Text("несуществующее".into())]);
    assert!(
        frame(
            &mut s,
            &ctx,
            vec![
                key(Key::Enter, Modifiers::NONE),
                key(Key::F5, Modifiers::NONE)
            ]
        )
        .is_empty()
    );
    assert!(s.palette.is_open());
    frame(&mut s, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    assert!(!s.palette.is_open());
    assert_eq!(s.query, "steam");
    assert!(ctx.memory(|m| m.has_focus(Id::new("task-manager-search-input"))));
    frame(&mut s, &ctx, vec![]);
    frame(&mut s, &ctx, vec![key(Key::K, Modifiers::CTRL)]);
    frame(&mut s, &ctx, vec![Event::Text("службы".into())]);
    frame(&mut s, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(s.page, Page::Services);
    frame(&mut s, &ctx, vec![]);
    frame(&mut s, &ctx, vec![key(Key::ArrowLeft, Modifiers::ALT)]);
    assert_eq!((s.page, s.query.as_str()), (Page::Processes, "steam"));
}
#[test]
fn hardware_command_keeps_the_original_key_when_an_adapter_disappears() {
    let ctx = geometry_context(true);
    let mut s = Shell::default();
    let gpu = |key: &str| Resource {
        key: key.into(),
        kind: Kind::Gpu,
        title: "GPU".into(),
        model: "RTX 5080".into(),
        disk_index: None,
        diagnostics: Default::default(),
        series: vec![],
        details: vec![],
        composition: vec![],
    };
    s.set_devices(&[gpu("original"), gpu("second")]);
    frame(&mut s, &ctx, vec![key(Key::K, Modifiers::CTRL)]);
    frame(&mut s, &ctx, vec![Event::Text("hotspot 5080".into())]);
    s.set_devices(&[gpu("second")]);
    let a = frame(&mut s, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert!(matches!(a.as_slice(),[Action::Hardware(key,Destination::Sensors)] if key=="original"));
}
#[test]
fn cancelling_during_keyboard_selection_does_not_run_the_command() {
    let ctx = geometry_context(true);
    let mut s = Shell::default();
    frame(&mut s, &ctx, vec![key(Key::K, Modifiers::CTRL)]);
    frame(&mut s, &ctx, vec![Event::Text("refresh".into())]);
    let actions = frame(
        &mut s,
        &ctx,
        vec![
            key(Key::Escape, Modifiers::NONE),
            key(Key::Enter, Modifiers::NONE),
        ],
    );
    assert!(!s.palette.is_open() && actions.is_empty());
}
#[test]
fn quick_filters_intersect_the_query_and_unknown_cpu_is_not_treated_as_load() {
    let a = rows::tests::record(110, 1, 0);
    let mut rs = [a.clone(), a.clone(), a];
    for (i, r) in rs.iter_mut().enumerate() {
        r.key.pid = 110 + i as u32;
        r.name = if i == 2 { "other" } else { "example" }.into();
        r.display_name = r.name.clone();
    }
    rs[0].cpu = None;
    rs[1].cpu = Some(21.);
    rs[2].cpu = Some(80.);
    let mut t = TableState::new(true);
    t.set_filter(rows::QuickFilter::Cpu);
    let filtered = t.listing(&rs, 1, "name:example", true);
    assert_eq!(filtered.matched, 1);
    assert!(filtered.position(rs[1].key).is_some());
    t.toggle_pin(rs[2].key);
    t.only_pins(true);
    assert_eq!(t.listing(&rs, 1, "name:example", true).matched, 0);
    assert_eq!(t.listing(&rs, 1, "", true).matched, 1);
    t.only_pins(false);
    t.set_filter(rows::QuickFilter::All);
    assert_eq!(t.listing(&rs, 1, "name:example", true).matched, 2);
}
#[test]
fn settings_search_exposes_one_named_switch_to_accessibility_and_space_toggles_it() {
    use egui::accesskit::{Action as A, ActionRequest, Role, Toggled};
    let ctx = geometry_context(false);
    ctx.enable_accesskit();
    let mut s = Shell::default();
    let mut prefs = crate::settings::Settings::default();
    let draw = |s: &mut Shell, prefs: &mut crate::settings::Settings, events| {
        ctx.begin_pass(geometry_input(1., events));
        s.show(&ctx, &[], 1, Totals::default(), |page, ui, q| {
            if page == Page::Settings {
                prefs
                    .show_filtered(ui, q, &mut crate::updates::Updates::default())
                    .unwrap();
            }
        });
        ctx.end_pass()
            .platform_output
            .accesskit_update
            .unwrap()
            .nodes
    };
    draw(&mut s, &mut prefs, vec![key(Key::Comma, Modifiers::CTRL)]);
    draw(&mut s, &mut prefs, vec![key(Key::F, Modifiers::CTRL)]);
    let nodes = draw(&mut s, &mut prefs, vec![Event::Text("ОКНО поверх".into())]);
    let switches: Vec<_> = nodes
        .iter()
        .filter(|(_, n)| n.role() == Role::CheckBox)
        .collect();
    assert_eq!(switches.len(), 1);
    let (id, node) = switches[0];
    assert_eq!(node.label(), Some("Поверх остальных окон"));
    assert_eq!(node.toggled(), Some(Toggled::False));
    assert!(node.description().is_some());
    draw(
        &mut s,
        &mut prefs,
        vec![Event::AccessKitActionRequest(ActionRequest {
            action: A::Focus,
            target: *id,
            data: None,
        })],
    );
    let nodes = draw(&mut s, &mut prefs, vec![key(Key::Space, Modifiers::NONE)]);
    assert!(prefs.on_top);
    assert!(
        nodes
            .iter()
            .any(|(i, n)| i == id && n.toggled() == Some(Toggled::True))
    );
    draw(&mut s, &mut prefs, vec![key(Key::F, Modifiers::CTRL)]);
    let nodes = draw(&mut s, &mut prefs, vec![Event::Text("无匹配".into())]);
    let reset = nodes
        .iter()
        .find(|(_, n)| {
            n.label() == Some("Очистить поиск")
                && n.role() == Role::Button
                && n.bounds().is_some_and(|r| r.y0 > 52.)
        })
        .unwrap()
        .0;
    draw(
        &mut s,
        &mut prefs,
        vec![Event::AccessKitActionRequest(ActionRequest {
            action: A::Click,
            target: reset,
            data: None,
        })],
    );
    assert!(s.query.is_empty() && prefs.on_top);
}
#[test]
fn command_bar_exposes_nonoverlapping_named_actions_at_minimum_size_and_maximum_zoom() {
    use egui::accesskit::Role;
    let ctx = geometry_context(true);
    ctx.enable_accesskit();
    let mut s = Shell {
        query: "поиск".into(),
        ..Default::default()
    };
    let w = 690. / 1.75;
    let h = 450. / 1.75;
    let output = ctx.run(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(w, h))),
            ..Default::default()
        },
        |ctx| {
            s.show(ctx, &[], 1, Totals::default(), |_, _, _| {});
        },
    );
    let nodes = output.platform_output.accesskit_update.unwrap().nodes;
    let bounds = |role, label: &str| {
        nodes
            .iter()
            .find(|(_, n)| n.role() == role && n.label() == Some(label))
            .and_then(|(_, n)| n.bounds())
            .unwrap()
    };
    let search = bounds(Role::TextInput, "Введите имя, издателя или PID для поиска");
    let clear = bounds(Role::Button, "Очистить поиск");
    let filter = bounds(Role::Button, "Быстрые фильтры процессов");
    let commands = bounds(
        Role::Button,
        "Найти команду, устройство или процесс (Ctrl+K)",
    );
    let pause = bounds(Role::Button, "Приостановить автообновление");
    assert!(search.width() > 32. && search.x1 <= clear.x0 && clear.x1 <= filter.x0);
    assert!(filter.x1 <= commands.x0 && commands.x1 <= pause.x0 && pause.x1 <= f64::from(w));
}
#[test]
fn arrow_navigation_leaves_sidebar_focus_on_the_selected_page() {
    let ctx = geometry_context(false);
    let mut s = Shell::default();
    frame(&mut s, &ctx, vec![]);
    ctx.memory_mut(|m| m.request_focus(Id::new(("tm-nav", Page::Processes))));
    frame(&mut s, &ctx, vec![]);
    frame(&mut s, &ctx, vec![key(Key::ArrowDown, Modifiers::NONE)]);
    assert_eq!(s.page, Page::Performance);
    assert!(ctx.memory(|m| m.has_focus(Id::new(("tm-nav", Page::Performance)))));
    frame(&mut s, &ctx, vec![key(Key::End, Modifiers::NONE)]);
    assert_eq!(s.page, Page::Settings);
}
