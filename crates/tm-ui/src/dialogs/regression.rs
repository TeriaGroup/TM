use super::*;
fn render(ctx: &Context, d: &mut Dialogs, w: f32, h: f32, events: Vec<Event>) -> FullOutput {
    ctx.begin_pass(RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(w, h))),
        events,
        ..Default::default()
    });
    d.show(ctx);
    ctx.end_pass()
}
fn button_inside(out: &FullOutput, label: &str, w: f32, h: f32) -> bool {
    out.shapes.iter().any(|s| {
        if let Shape::Text(t) = &s.shape
            && t.galley.job.text == label
        {
            let b = Rect::from_min_size(t.pos, t.galley.size());
            eprintln!("{label}: {b:?} vs clip {:?}, screen {w}x{h}", s.clip_rect);
            s.clip_rect.expand(1.).contains_rect(b)
                && Rect::from_min_size(Pos2::ZERO, vec2(w, h)).contains_rect(b)
        } else {
            false
        }
    })
}
#[test]
fn affinity_apply_and_cancel_fit_a_short_zoomed_window() {
    let ctx = Context::default();
    crate::fonts(&ctx);
    use tm_windows::details::affinity::{Binding, Core, Group, Snapshot, Target};
    let key = ProcessKey {
        pid: 67,
        created_at: Some(3),
    };
    let mut view = placement::View::new(key, "Проверка".into(), false);
    view.accept(placement::Update::Editor(
        Snapshot {
            target: Target::Process(key),
            current: Binding { group: 0, mask: 1 },
            groups: vec![Group {
                id: 0,
                available: usize::MAX,
                cores: (0..usize::BITS / 2)
                    .map(|n| Core {
                        index: n as usize,
                        mask: 3usize << (2 * n),
                    })
                    .collect(),
            }],
            multiple_system_groups: false,
            read_only: None,
        },
        false,
    ));
    let mut d = Dialogs {
        dialog: Some(Dialog::Placement(Box::new(view))),
        ..Default::default()
    };
    for (w, h) in [(420., 259.), (760., 440.)] {
        let mut last = None;
        for _ in 0..4 {
            last = Some(render(&ctx, &mut d, w, h, vec![]));
        }
        let out = last.unwrap();
        for s in ["Применить", "Закрыть"] {
            assert!(
                button_inside(&out, s, w, h),
                "не видна кнопка {s} при {w}×{h}"
            );
        }
    }
}
#[test]
fn long_wait_chains_leave_the_close_action_visible() {
    let ctx = Context::default();
    crate::fonts(&ctx);
    let mut d = Dialogs {
        dialog: Some(Dialog::Chain(
            "example · PID 456".into(),
            (0..90)
                .map(|i| format!("Поток {i} ожидает ответа"))
                .collect(),
        )),
        ..Default::default()
    };
    for _ in 0..3 {
        render(&ctx, &mut d, 420., 259., vec![]);
    }
    let out = render(&ctx, &mut d, 420., 259., vec![]);
    assert!(button_inside(&out, "Закрыть", 420., 259.));
}
fn worker_reply(d: &mut Dialogs, ctx: &Context, result: io::Result<Reply>) {
    d.perform(ctx, move || result);
    let until = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while d.busy && std::time::Instant::now() < until {
        d.receive(ctx);
        std::thread::yield_now();
    }
    assert!(!d.busy);
}
#[test]
fn a_failed_run_preserves_the_command_and_its_editable_form() {
    let ctx = Context::default();
    let mut d = Dialogs {
        dialog: Some(Dialog::Run {
            command: "test-app --example".into(),
            admin: false,
            focus: false,
        }),
        ..Default::default()
    };
    worker_reply(&mut d, &ctx, Err(io::Error::other("example not found")));
    assert!(
        matches!(&d.dialog,Some(Dialog::Run{command,focus:true,..}) if command=="test-app --example")
    );
    let _ = render(&ctx, &mut d, 700., 430., vec![]);
    let out = render(&ctx, &mut d, 700., 430., vec![]);
    assert!(button_inside(&out, "example not found", 700., 430.));
}
#[test]
fn cancelling_the_native_picker_returns_focus_to_the_existing_command() {
    let ctx = Context::default();
    let mut d = Dialogs {
        dialog: Some(Dialog::Run {
            command: "example".into(),
            admin: false,
            focus: false,
        }),
        ..Default::default()
    };
    worker_reply(&mut d, &ctx, Ok(Reply::Picked(None)));
    assert!(matches!(d.dialog,Some(Dialog::Run{ref command,focus:true,..}) if command=="example"));
}
#[test]
fn the_priority_confirmation_identifies_the_requested_class_before_applying_it() {
    let ctx = Context::default();
    let mut d = Dialogs::default();
    d.dispatch(
        Action::Priority(
            ProcessKey {
                pid: 23,
                created_at: Some(1),
            },
            0x4000,
        ),
        &[],
        &ctx,
    );
    assert!(
        matches!(d.dialog,Some(Dialog::Confirm{ref body,..}) if body.contains("Ниже среднего")&&body.contains("23"))
    );
}
