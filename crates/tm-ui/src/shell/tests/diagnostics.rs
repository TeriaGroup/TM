use super::*;
use egui::accesskit::{Action as UiAction, ActionData, ActionRequest, Node, NodeId, Role};
use rows::tests::record;

fn draw(
    ctx: &Context,
    s: &mut Shell,
    rows: &[Record],
    gen_: u64,
    events: Vec<Event>,
) -> FullOutput {
    ctx.begin_pass(geometry_input(1., events));
    assert!(
        s.show(ctx, rows, gen_, Totals::default(), |_, _, _| {})
            .is_empty()
    );
    ctx.end_pass()
}
fn nodes(out: &FullOutput) -> &[(NodeId, Node)] {
    &out.platform_output.accesskit_update.as_ref().unwrap().nodes
}
fn id(out: &FullOutput, title: &str) -> NodeId {
    nodes(out)
        .iter()
        .rev()
        .find(|(_, n)| {
            n.label() == Some(title)
                && matches!(n.role(), Role::Button | Role::TextInput | Role::Tab)
        })
        .map(|(id, _)| *id)
        .unwrap_or_else(|| panic!("control missing: {title}"))
}
fn click(id: NodeId) -> Event {
    Event::AccessKitActionRequest(ActionRequest {
        action: UiAction::Click,
        target: id,
        data: None,
    })
}
fn set(id: NodeId, v: &str) -> Event {
    Event::AccessKitActionRequest(ActionRequest {
        action: UiAction::SetValue,
        target: id,
        data: Some(ActionData::Value(v.into())),
    })
}
#[test]
fn diagnostic_library_applies_a_real_recipe_and_persists_named_queries_only_on_request() {
    let ctx = geometry_context(false);
    ctx.enable_accesskit();
    let mut s = Shell::default();
    let mut rs = [record(301, 1, 0), record(302, 2, 0)];
    rs[0].cpu = Some(12.);
    std::sync::Arc::make_mut(&mut rs[0].graphics).gpu.percent = Some(15.);
    let hotkey = || key(Key::F, Modifiers::CTRL | Modifiers::SHIFT);
    let frame = |s: &mut Shell, e| draw(&ctx, s, &rs, 1, e);
    frame(&mut s, vec![]);
    frame(&mut s, vec![hotkey()]);
    let out = frame(&mut s, vec![]);
    let out = frame(
        &mut s,
        vec![set(id(&out, "Найти в библиотеке"), "ОДНОВРЕМЕННО")],
    );
    frame(
        &mut s,
        vec![click(id(&out, "Одновременно заняты ЦП и GPU"))],
    );
    assert_eq!(s.query, "cpu>5 gpu>10");
    assert_eq!(s.processes.listing(&rs, 1, &s.query, false).matched, 1);
    frame(&mut s, vec![]);
    frame(&mut s, vec![hotkey()]);
    let out = frame(&mut s, vec![]);
    frame(&mut s, vec![click(id(&out, "Мои запросы"))]);
    let out = frame(&mut s, vec![]);
    let out = frame(
        &mut s,
        vec![set(id(&out, "Название запроса"), "Моя диагностика")],
    );
    frame(&mut s, vec![click(id(&out, "Сохранить запрос"))]);
    let saved = serde_json::to_string(&s.preferences()).unwrap();
    let mut restored = Shell::default();
    restored.apply_preferences(&serde_json::from_str(&saved).unwrap());
    assert_eq!(restored.library.saved[0].query, "cpu>5 gpu>10");
    let out = frame(&mut s, vec![]);
    frame(&mut s, vec![click(id(&out, "Удалить"))]);
    assert!(s.library.saved.is_empty());
}
#[test]
fn population_summary_copies_coverage_and_drills_into_the_visible_group() {
    let ctx = geometry_context(true);
    ctx.enable_accesskit();
    let mut s = Shell::default();
    let mut rs = [record(80, 10, 0), record(81, 20, 80), record(82, 30, 0)];
    rs[0].name = "Editor.exe".into();
    rs[1].name = "Editor.exe".into();
    rs[2].name = "other.exe".into();
    rs[0].memory = Some(1024);
    rs[1].memory = None;
    let frame = |s: &mut Shell, e| draw(&ctx, s, &rs, 1, e);
    frame(&mut s, vec![]);
    frame(
        &mut s,
        vec![key(Key::G, Modifiers::CTRL | Modifiers::SHIFT)],
    );
    let out = frame(&mut s, vec![]);
    let out = frame(&mut s, vec![set(id(&out, "Найти группу"), "editor")]);
    let out = frame(&mut s, vec![click(id(&out, "Копировать TSV"))]);
    assert!(out.platform_output.commands.iter().any(|cmd|matches!(cmd,egui::OutputCommand::CopyText(v) if v.contains("Editor.exe")&&v.contains("\t1\t2")&&!v.contains("other.exe"))));
    let out = frame(&mut s, vec![]);
    frame(&mut s, vec![click(id(&out, "Editor.exe"))]);
    assert_eq!(s.query, "exe=\"Editor.exe\"");
    assert_eq!(s.processes.listing(&rs, 1, &s.query, false).matched, 2);
}
#[test]
fn table_profiles_and_exports_keep_real_column_order_quoted_text_and_process_identity() {
    use rows::Field;
    let mut labels = std::collections::HashSet::new();
    for &(name, fields, sort) in super::super::workspace::PROFILES {
        assert!(labels.insert(name));
        assert_eq!(fields.first(), Some(&Field::Name));
        assert!(fields.contains(&sort));
        assert_eq!(
            fields
                .iter()
                .collect::<std::collections::HashSet<_>>()
                .len(),
            fields.len()
        );
        assert!(fields.iter().all(
            |f| !matches!(f,Field::Extra(n) if *n>=tm_windows::details::extra::Extra::COLUMNS.len())
        ));
    }
    let mut r = record(510, 312, 0);
    r.name = "A,\"B\"".into();
    let rs = [r];
    let state = TableState::new(true);
    let listing = state.list(&rs, "", true);
    let fields = [Field::Pid, Field::Name];
    assert_eq!(
        super::super::workspace::delimited(&fields, &listing, &rs, true, true),
        "ИД процесса,Имя\r\n510,\"A,\"\"B\"\"\""
    );
    let j: serde_json::Value =
        serde_json::from_str(&super::super::workspace::json(&fields, &listing, &rs, true)).unwrap();
    assert_eq!(j["rows"][0]["cells"][1], "A,\"B\"");
    assert_eq!(j["rows"][0]["created_at"], 312);
}
#[test]
fn text_fields_search_the_selected_property_not_a_nearby_display_name() {
    use crate::shell::query::Query;
    use std::sync::Arc;
    use tm_windows::performance::graphics::{DeviceInfo, DeviceUsage, Slot};
    let mut r = record(804, 201, 13);
    r.name = "tool.exe".into();
    r.display_name = "Монитор".into();
    r.description = "Сбор событий".into();
    r.path = Some(r"C:\Tools\tool.exe".into());
    r.user = r"LAB\Иван".into();
    r.priority = Some(0x8000);
    let slot = Slot::Gpu(1);
    Arc::make_mut(&mut r.graphics).devices.insert(
        slot,
        DeviceUsage {
            info: Arc::new(DeviceInfo {
                slot,
                model: "Adapter «Север»".into(),
                dedicated_capacity: None,
                shared_capacity: None,
            }),
            dedicated: None,
            shared: None,
            engines: Default::default(),
            memory_source: Default::default(),
            pdh_dedicated: None,
            rejected: false,
            corrected: false,
        },
    );
    for (yes, no) in [
        ("exe=tool.exe", "exe=монитор"),
        ("title=монитор", "title=tool.exe"),
        ("description:событий", "description:tool.exe"),
        (r#"folder="C:\Tools""#, r#"folder="C:\Tools\tool.exe""#),
        ("domain=lab", "domain=иван"),
        ("account=иван", "account=lab"),
        (r#"priority="выше среднего""#, "priority=высокий"),
        ("adapter:север", "adapter:tool"),
        ("source:unavailable", "source:etw"),
    ] {
        assert!(Query::new(yes).matches(&r), "{yes}");
        assert!(!Query::new(no).matches(&r), "{no}");
    }
}
