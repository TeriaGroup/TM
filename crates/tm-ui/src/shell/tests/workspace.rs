use super::super::{
    query::Query,
    rows::{Field, Usage},
    workspace as ws,
};
use super::*;
fn target(out: &FullOutput, text: &str) -> Pos2 {
    out.shapes
        .iter()
        .rev()
        .find_map(|v| {
            if let Shape::Text(t) = &v.shape
                && t.galley.job.text == text
            {
                let rect = t
                    .galley
                    .rect
                    .translate(t.pos.to_vec2())
                    .intersect(v.clip_rect);
                rect.is_positive().then(|| rect.center())
            } else {
                None
            }
        })
        .unwrap_or_else(|| panic!("control missing: {text}"))
}
#[test]
fn column_context_fits_moves_and_hides_the_pointed_field() {
    let ctx = geometry_context(false);
    let mut s = Shell {
        page: Page::Details,
        navigation_open: Some(false),
        ..Default::default()
    };
    let records = [rows::tests::record(21571, 20, 1)];
    let mut time = 0.;
    let mut frame = |s: &mut Shell, pos: Option<Pos2>, button: Option<(PointerButton, bool)>| {
        let mut events = vec![];
        if let Some(p) = pos {
            events.push(Event::PointerMoved(p));
            if let Some((button, pressed)) = button {
                events.push(Event::PointerButton {
                    pos: p,
                    button,
                    pressed,
                    modifiers: Modifiers::NONE,
                });
            }
        }
        time += 0.12;
        let mut input = geometry_input(1., events);
        input.time = Some(time);
        ctx.begin_pass(input);
        s.show(&ctx, &records, 1, Default::default(), |_, _, _| ());
        ctx.end_pass()
    };
    for label in ["По содержимому", "Сдвинуть влево", "Скрыть столбец"]
    {
        frame(&mut s, None, None);
        let p = target(&frame(&mut s, None, None), "Память");
        frame(&mut s, Some(p), Some((PointerButton::Secondary, true)));
        frame(&mut s, Some(p), Some((PointerButton::Secondary, false)));
        let p = target(&frame(&mut s, None, None), label);
        frame(&mut s, Some(p), Some((PointerButton::Primary, true)));
        frame(&mut s, Some(p), Some((PointerButton::Primary, false)));
        if label == "По содержимому" {
            assert!(
                s.details
                    .view
                    .widths
                    .iter()
                    .any(|(f, _)| *f == Field::Memory)
            );
        }
        if label == "Сдвинуть влево" {
            assert_eq!(s.details.columns[3], Field::Memory);
        }
    }
    assert!(!s.details.columns.contains(&Field::Memory));
}
#[test]
fn compound_search_keeps_phrases_numeric_units_and_unknowns_distinct() {
    let mut r = rows::tests::record(1401, 900, 73);
    r.display_name = "Steam Client Helper".into();
    r.user = r"WORK\Иван".into();
    r.memory = Some(1024 << 20);
    r.cpu = Some(1.5);
    for good in [
        r#""Steam Client" -renderer"#,
        r#"user:"work\Иван" pid:1401 parent:73"#,
        "ram>800 cpu<1,6 session:1 type:app",
        "publisher:изд path:browser -gpu>0",
    ] {
        assert!(Query::new(good).matches(&r), "{good}");
    }
    for bad in [
        "pid:14",
        "cpu>1.5",
        "gpu>0",
        "ram<1024",
        "session:x",
        "type:windows",
        "steam -helper",
        "net>NaN",
        "cpu>inf",
        "-pid:not-a-number",
    ] {
        assert!(!Query::new(bad).matches(&r), "{bad}");
    }
}
#[test]
fn pinned_instances_do_not_transfer_to_reused_pids() {
    let mut s = TableState::new(true);
    let mut rs = [
        rows::tests::record(28, 19, 0),
        rows::tests::record(29, 21, 0),
    ];
    s.toggle_pin(rs[0].key);
    s.only_pins(true);
    assert_eq!(s.listing(&rs, 1, "", true).matched, 1);
    rs[0].key.created_at = Some(50);
    assert_eq!(s.listing(&rs, 2, "", true).matched, 0);
    assert!(s.pins.is_empty());
    rs[1].key.created_at = None;
    s.toggle_pin(rs[1].key);
    assert!(s.pins.is_empty());
}
#[test]
fn measured_width_is_keyed_by_field_and_export_respects_column_order() {
    let ctx = geometry_context(false);
    let mut shell = Shell::default();
    let f = [Field::Pid, Field::Name, Field::Memory];
    shell.details.view.set_width(Field::Memory, 155.);
    let mut other = Shell::default();
    other.apply_preferences(&shell.preferences());
    let _ = ctx.run(Default::default(), |ctx| {
        CentralPanel::default().show(ctx, |ui| {
            for available in [275., 970., 1511.] {
                let (w, canvas) = ws::layout(ui, &f, &other.details.view, available);
                assert_eq!(w[2], 155.);
                assert!(canvas >= available);
            }
        });
    });
    let mut r = rows::tests::record(29, 21, 0);
    r.name = "Имя\tс\nпереносом".into();
    let data = [r];
    let l = other.details.list(&data, "pid:29", true);
    let exp = ws::tsv(&f, &l, &data, true);
    let lines: Vec<_> = exp.split("\r\n").collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0], "ИД процесса\tИмя\tПамять");
    assert_eq!(
        lines[1],
        format!(
            "29\tИмя с переносом\t{}",
            rows::cell(Field::Memory, &data[0], &Usage::from_record(&data[0]), true)
        )
    );
}
#[test]
fn back_forward_preserve_queries_and_a_new_destination_discards_forward_history() {
    let ctx = geometry_context(true);
    let mut s = Shell::default();
    s.query = "процесс".into();
    s.navigate(Page::Services);
    s.query = "служба".into();
    s.navigate(Page::History);
    let press = |s: &mut Shell, k| {
        ctx.begin_pass(geometry_input(1., vec![key(k, Modifiers::ALT)]));
        s.show(&ctx, &[], 1, Default::default(), |_, _, _| ());
        let _ = ctx.end_pass();
    };
    press(&mut s, Key::ArrowLeft);
    assert_eq!((s.page, s.query.as_str()), (Page::Services, "служба"));
    press(&mut s, Key::ArrowLeft);
    assert_eq!(s.query, "процесс");
    press(&mut s, Key::ArrowRight);
    assert_eq!(s.query, "служба");
    s.navigate(Page::Users);
    press(&mut s, Key::ArrowRight);
    assert_eq!(s.page, Page::Users);
}
#[test]
fn paging_keys_bookmark_and_keyboard_help_are_routed_through_the_shell() {
    let ctx = geometry_context(false);
    let mut s = Shell {
        page: Page::Details,
        ..Default::default()
    };
    let records: Vec<_> = (1..=90)
        .map(|n| rows::tests::record(n, n.into(), 0))
        .collect();
    let call = |s: &mut Shell, events| {
        ctx.begin_pass(geometry_input(1., events));
        let a = s.show(&ctx, &records, 1, Default::default(), |_, _, _| ());
        let _ = ctx.end_pass();
        a
    };
    call(&mut s, vec![]);
    call(&mut s, vec![key(Key::End, Modifiers::NONE)]);
    assert_eq!(s.selected, Some(records[89].key));
    call(&mut s, vec![key(Key::PageUp, Modifiers::NONE)]);
    assert!(s.selected.is_some_and(|k| k.pid < 89 && k.pid > 1));
    call(&mut s, vec![key(Key::Home, Modifiers::NONE)]);
    call(&mut s, vec![key(Key::D, Modifiers::CTRL)]);
    assert!(s.details.pins.contains(&records[0].key));
    call(&mut s, vec![key(Key::F1, Modifiers::NONE)]);
    assert!(s.help_open);
    assert!(
        call(
            &mut s,
            vec![
                key(Key::Delete, Modifiers::NONE),
                key(Key::F5, Modifiers::NONE)
            ]
        )
        .is_empty()
    );
    call(&mut s, vec![key(Key::Escape, Modifiers::NONE)]);
    assert!(!s.help_open);
}
