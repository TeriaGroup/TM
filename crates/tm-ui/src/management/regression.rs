use super::*;
use egui::{
    CentralPanel, Context, Event, FullOutput, Key, Modifiers, Pos2, RawInput, Rect, Shape, vec2,
};
fn frame(
    m: &mut Management,
    ctx: &Context,
    page: Page,
    query: &str,
    width: f32,
    events: Vec<Event>,
) -> FullOutput {
    ctx.begin_pass(RawInput {
        events,
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 400.))),
        ..Default::default()
    });
    CentralPanel::default().show(ctx, |ui| m.show(page, ui, query, &[]));
    ctx.end_pass()
}
fn has(out: &FullOutput, label: &str) -> bool {
    out.shapes
        .iter()
        .any(|s| matches!(&s.shape,Shape::Text(t) if t.galley.job.text==label))
}
fn setup() -> Management {
    let mut m = Management::default();
    m.set_cadence(None);
    for kind in [Kind::Services, Kind::Users, Kind::Startup] {
        m.last.insert(kind, Instant::now());
    }
    m
}
#[test]
fn stopped_services_do_not_match_a_phantom_zero_pid() {
    let mut m = setup();
    m.service_rows.push(services::Service {
        name: "svc".into(),
        display: "Example service".into(),
        pid: 0,
        state: 1,
        accepts_stop: false,
    });
    let ctx = Context::default();
    frame(&mut m, &ctx, Page::Services, "0", 900., vec![]);
    let out = frame(&mut m, &ctx, Page::Services, "0", 900., vec![]);
    assert!(!has(&out, "Example service"));
    assert!(has(&out, "Подходящие службы не найдены."));
}
#[test]
fn a_visible_session_state_can_be_searched() {
    let mut m = setup();
    m.user_rows.push(sessions::Session {
        id: 3,
        name: "TEST\\Alice".into(),
        station: "Console".into(),
        state: 0,
        logon_time: Some(10),
    });
    let ctx = Context::default();
    frame(&mut m, &ctx, Page::Users, "активен", 900., vec![]);
    let out = frame(&mut m, &ctx, Page::Users, "активен", 900., vec![]);
    assert!(has(&out, "TEST\\Alice"));
}
#[test]
fn services_use_the_last_visible_rows_if_no_description_is_selected() {
    let mut m = setup();
    m.service_rows = (1..80)
        .map(|i| services::Service {
            name: format!("service-{i:02}"),
            display: "Display".into(),
            pid: i,
            state: 4,
            accepts_stop: true,
        })
        .collect();
    let ctx = Context::default();
    frame(&mut m, &ctx, Page::Services, "", 980., vec![]);
    let out = frame(&mut m, &ctx, Page::Services, "", 980., vec![]);
    let max = out
        .shapes
        .iter()
        .filter_map(|s| {
            if let Shape::Text(t) = &s.shape
                && t.galley.job.text.starts_with("service-")
            {
                Some(
                    t.galley
                        .rect
                        .translate(t.pos.to_vec2())
                        .intersect(s.clip_rect)
                        .bottom(),
                )
            } else {
                None
            }
        })
        .fold(0f32, f32::max);
    assert!(400. - max < 48., "last row at {max}");
}
#[test]
fn startup_with_no_selection_does_not_imply_that_selected_item_is_enabled() {
    let mut m = setup();
    let ctx = Context::default();
    frame(&mut m, &ctx, Page::Startup, "", 850., vec![]);
    let out = frame(&mut m, &ctx, Page::Startup, "", 850., vec![]);
    assert!(has(&out, "Изменить запуск"));
    assert!(!has(&out, "Отключить при входе"));
}
#[test]
fn missing_metrics_are_visibly_distinct_from_numerical_values() {
    let cell = table::Cell::metric(Some(f64::NAN), table::percent);
    assert_eq!(cell.text, "—");
}
#[test]
fn multi_terabyte_values_use_their_own_unit_in_the_tables() {
    assert_eq!(table::bytes((1u64 << 40) as f64), "1,0 ТиБ");
}
#[test]
fn numeric_cells_of_different_lengths_align_at_the_units_edge() {
    let ctx = Context::default();
    let render = || {
        ctx.run(Default::default(), |ctx| {
            CentralPanel::default().show(ctx, |ui| {
                table::draw(
                    ui,
                    "align",
                    &[("Память", 155.)],
                    vec![
                        table::Row {
                            key: 1,
                            cells: vec![table::Cell::metric(Some(12.), table::bytes)],
                        },
                        table::Row {
                            key: 2,
                            cells: vec![table::Cell::metric(Some(1024. * 128.), table::bytes)],
                        },
                    ],
                    &mut table::Sort::default(),
                    None,
                    180.,
                );
            });
        })
    };
    render();
    let out = render();
    let right = |text: &str| {
        out.shapes
            .iter()
            .find_map(|v| {
                if let Shape::Text(t) = &v.shape
                    && t.galley.job.text == text
                {
                    Some(t.galley.rect.translate(t.pos.to_vec2()).right())
                } else {
                    None
                }
            })
            .unwrap()
    };
    assert!((right("12 Б") - right("128,0 КиБ")).abs() < 1.);
}
#[test]
fn session_confirmation_names_one_session_even_with_two_logins_for_the_same_user() {
    let session = sessions::Session {
        id: 73,
        name: "TEST\\Alice".into(),
        station: "RDP".into(),
        state: 0,
        logon_time: Some(3),
    };
    assert!(Action::Session(session, true).prompt().contains("ID 73"));
}
#[test]
fn clicking_a_new_user_updates_the_details_caption_in_the_same_frame() {
    let mut m = setup();
    let a = session();
    let b = sessions::Session {
        id: 8,
        name: "Betty".into(),
        ..a.clone()
    };
    m.user = Some(a.id);
    m.user_rows = vec![a, b];
    let ctx = Context::default();
    render(&mut m, &ctx, Page::Users, &[], vec![]);
    let o = render(&mut m, &ctx, Page::Users, &[], vec![]);
    let p = o
        .shapes
        .iter()
        .find_map(|s| {
            if let Shape::Text(t) = &s.shape
                && t.galley.job.text == "Betty"
            {
                Some(t.galley.rect.translate(t.pos.to_vec2()).center())
            } else {
                None
            }
        })
        .unwrap();
    let event = |pressed| {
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
    render(&mut m, &ctx, Page::Users, &[], event(true));
    let o = render(&mut m, &ctx, Page::Users, &[], event(false));
    assert_eq!(m.user, Some(8));
    assert!(has(&o, "Процессы пользователя Betty"));
}
fn session() -> sessions::Session {
    sessions::Session {
        id: 2,
        name: "anna".into(),
        station: "Console".into(),
        state: 0,
        logon_time: Some(20),
    }
}
fn service() -> services::Service {
    services::Service {
        name: "TestSvc".into(),
        display: "Test service".into(),
        pid: 99,
        state: 4,
        accepts_stop: true,
    }
}
fn render(
    m: &mut Management,
    ctx: &Context,
    p: Page,
    rs: &[Record],
    events: Vec<Event>,
) -> FullOutput {
    ctx.begin_pass(RawInput {
        events,
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1050., 600.))),
        ..Default::default()
    });
    CentralPanel::default().show(ctx, |ui| m.show(p, ui, "", rs));
    ctx.end_pass()
}
fn click(m: &mut Management, ctx: &Context, page: Page, name: &str) {
    render(m, ctx, page, &[], vec![]);
    let out = render(m, ctx, page, &[], vec![]);
    let p = out
        .shapes
        .iter()
        .find_map(|v| {
            if let Shape::Text(t) = &v.shape
                && t.galley.job.text == name
            {
                Some(t.galley.rect.translate(t.pos.to_vec2()).center())
            } else {
                None
            }
        })
        .unwrap();
    for pressed in [true, false] {
        render(
            m,
            ctx,
            page,
            &[],
            vec![
                Event::PointerMoved(p),
                Event::PointerButton {
                    button: egui::PointerButton::Primary,
                    pos: p,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
    }
}
#[test]
fn a_recycled_windows_session_is_not_selected_as_if_it_were_the_old_login() {
    let mut m = setup();
    let old = session();
    m.user = Some(old.id);
    m.user_rows = vec![old.clone()];
    m.jobs = Some(Worker::with_reply(Reply::Users(Ok(vec![
        sessions::Session {
            logon_time: Some(70),
            ..old
        },
    ]))));
    m.drain();
    assert!(m.user.is_none());
}
#[test]
fn incomplete_per_user_totals_have_a_visible_coverage_marker() {
    let mut m = setup();
    m.user_rows = vec![session()];
    let rs = [Some(1u64 << 20), None]
        .into_iter()
        .enumerate()
        .map(|(i, value)| {
            let mut r = crate::shell::test_record(73 + i as u32, i as u64 + 3, 1);
            r.session = 2;
            r.user = "anna".into();
            r.memory = value;
            r
        })
        .collect::<Vec<_>>();
    let ctx = Context::default();
    render(&mut m, &ctx, Page::Users, &rs, vec![]);
    assert!(has(
        &render(&mut m, &ctx, Page::Users, &rs, vec![]),
        "1,0 МиБ*"
    ));
}
#[test]
fn an_absent_wts_domain_does_not_hide_processes_with_a_qualified_owner() {
    let mut m = setup();
    m.user_rows = vec![session()];
    let mut r = crate::shell::test_record(23, 10, 1);
    r.session = 2;
    r.user = "WORK\\ANNA".into();
    r.memory = Some(2 << 20);
    let ctx = Context::default();
    let rs = [r];
    render(&mut m, &ctx, Page::Users, &rs, vec![]);
    assert!(has(
        &render(&mut m, &ctx, Page::Users, &rs, vec![]),
        "2,0 МиБ"
    ));
}
#[test]
fn disconnect_is_not_offered_again_for_a_disconnected_session() {
    let mut m = setup();
    let mut s = session();
    s.state = 4;
    m.user = Some(s.id);
    m.user_rows = vec![s];
    click(&mut m, &Context::default(), Page::Users, "Отключить");
    assert!(m.confirm.is_none());
}
#[test]
fn a_down_session_is_not_described_as_a_transition() {
    let mut s = session();
    s.state = 8;
    assert_eq!(s.state_name(), "Не работает");
}
#[test]
fn service_commands_do_not_use_a_stale_inventory_after_an_access_error() {
    let mut m = setup();
    let s = service();
    m.service = Some(s.name.clone());
    m.service_rows = vec![s];
    m.jobs = Some(Worker::with_reply(Reply::Services(Err(
        std::io::Error::other("нет доступа"),
    ))));
    click(&mut m, &Context::default(), Page::Services, "Остановить");
    assert!(m.confirm.is_none());
}
#[test]
fn a_service_description_error_is_not_presented_as_its_description() {
    let mut m = setup();
    let s = service();
    m.service = Some(s.name.clone());
    m.jobs = Some(Worker::with_reply(Reply::Description(
        s.name.clone(),
        Err(std::io::Error::other("отказ")),
    )));
    m.service_rows = vec![s];
    let ctx = Context::default();
    render(&mut m, &ctx, Page::Services, &[], vec![]);
    assert!(has(
        &render(&mut m, &ctx, Page::Services, &[], vec![]),
        "Не удалось прочитать описание: отказ"
    ));
}
#[test]
fn recycled_pid_cannot_populate_the_services_filter_of_a_departed_instance() {
    let mut m = setup();
    let mut r = crate::shell::test_record(99, 15, 1);
    m.focus_services(r.key);
    m.last.insert(Kind::Services, Instant::now());
    r.key.created_at = Some(50);
    m.service_rows = vec![service()];
    let ctx = Context::default();
    render(
        &mut m,
        &ctx,
        Page::Services,
        std::slice::from_ref(&r),
        vec![],
    );
    assert!(!has(
        &render(&mut m, &ctx, Page::Services, &[r], vec![]),
        "TestSvc"
    ));
}
#[test]
fn escape_leaves_other_management_controls_available_after_confirmation() {
    let mut m = setup();
    let ctx = Context::default();
    m.confirm = Some(Action::Service("example".into(), services::Action::Stop));
    frame(&mut m, &ctx, Page::Services, "", 420., vec![]);
    frame(&mut m, &ctx, Page::Services, "", 420., vec![]);
    frame(
        &mut m,
        &ctx,
        Page::Services,
        "",
        420.,
        vec![Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
    assert!(m.confirm.is_none());
}
