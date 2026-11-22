use super::*;
fn frame(
    ctx: &Context,
    s: &mut Shell,
    rs: &[Record],
    events: Vec<Event>,
) -> (Vec<Action>, FullOutput) {
    ctx.begin_pass(geometry_input(1., events));
    let a = s.show(ctx, rs, 1, Default::default(), |_, _, _| ());
    (a, ctx.end_pass())
}
#[test]
fn filtering_does_not_destroy_selection_or_act_on_hidden_row() {
    let ctx = geometry_context(false);
    let mut s = Shell::default();
    let rs = [rows::tests::record(24973, 100, 1)];
    s.selected = Some(rs[0].key);
    frame(&ctx, &mut s, &rs, vec![]);
    s.query = "нет совпадений".into();
    let (a, _) = frame(
        &ctx,
        &mut s,
        &rs,
        vec![key(Key::Delete, Modifiers::NONE), Event::Copy],
    );
    assert!(a.is_empty());
    assert_eq!(s.selected, Some(rs[0].key));
    s.query.clear();
    let (a, _) = frame(&ctx, &mut s, &rs, vec![Event::Copy]);
    assert!(matches!(a.as_slice(), [Action::Copy(_)]));
}
#[test]
fn hidden_sort_does_not_survive_a_settings_round_trip() {
    let mut s = Shell::default();
    s.details.sort_by(rows::Field::Memory);
    s.details.columns.retain(|f| *f != rows::Field::Memory);
    let mut other = Shell::default();
    other.apply_preferences(&s.preferences());
    assert!(other.details.columns.contains(&other.details.sort));
}
#[test]
fn refreshing_does_not_escape_the_process_modal() {
    let ctx = geometry_context(true);
    let mut s = Shell::default();
    let rs = [rows::tests::record(24973, 100, 1)];
    s.selected = Some(rs[0].key);
    s.processes.inspector = Some((rs[0].key, false));
    frame(&ctx, &mut s, &rs, vec![]);
    frame(&ctx, &mut s, &rs, vec![]);
    let (actions, _) = frame(&ctx, &mut s, &rs, vec![key(Key::F5, Modifiers::NONE)]);
    assert!(actions.is_empty());
}
#[test]
fn refocusing_search_selects_the_previous_query_including_unicode() {
    let ctx = geometry_context(false);
    let mut s = Shell {
        query: "старый🔎 запрос".into(),
        ..Default::default()
    };
    frame(&ctx, &mut s, &[], vec![]);
    frame(&ctx, &mut s, &[], vec![key(Key::F, Modifiers::CTRL)]);
    frame(&ctx, &mut s, &[], vec![Event::Text("новый".into())]);
    assert_eq!(s.query, "новый");
}
#[test]
fn inspector_distinguishes_a_filtered_process_from_an_exited_instance() {
    let ctx = geometry_context(true);
    let mut s = Shell::default();
    let rs = [rows::tests::record(8291, 10, 1)];
    s.processes.inspector = Some((rs[0].key, false));
    s.query = "unmatched".into();
    frame(&ctx, &mut s, &rs, vec![]);
    let (_, out) = frame(&ctx, &mut s, &rs, vec![]);
    let labels: Vec<_> = out
        .shapes
        .iter()
        .filter_map(|s| {
            if let Shape::Text(t) = &s.shape {
                Some(t.galley.job.text.as_str())
            } else {
                None
            }
        })
        .collect();
    assert!(!labels.iter().any(|t| t.contains("больше нет")));
    assert!(labels.iter().any(|t| t.contains("8291")));
}
#[test]
fn low_nonzero_network_activity_is_not_labelled_zero() {
    let mut r = rows::tests::record(23, 1, 0);
    r.network_bps = Some(125.);
    let u = rows::Usage::from_record(&r);
    assert_eq!(rows::cell(rows::Field::Network, &r, &u, true), "1,0 Кбит/с");
}
#[test]
fn hot_cpu_below_display_precision_is_not_reported_as_idle() {
    let mut r = rows::tests::record(23, 1, 0);
    r.cpu = Some(0.019);
    let u = rows::Usage::from_record(&r);
    assert!(rows::cell(rows::Field::Cpu, &r, &u, true).starts_with('<'));
}
#[test]
fn mouse_release_after_reorder_does_not_select_the_replacement_process() {
    let ctx = geometry_context(true);
    let mut s = Shell {
        page: Page::Details,
        ..Default::default()
    };
    let mut rs = [
        rows::tests::record(20, 10, 0),
        rows::tests::record(22, 12, 0),
    ];
    rs[0].name = "A.exe".into();
    rs[1].name = "Z.exe".into();
    for r in &mut rs {
        r.path = None;
    }
    let mut generation = 1;
    let mut show = |s: &mut Shell, records: &[Record], events| {
        ctx.begin_pass(geometry_input(1., events));
        generation += 1;
        s.show(&ctx, records, generation, Default::default(), |_, _, _| ());
        ctx.end_pass()
    };
    show(&mut s, &rs, vec![]);
    let out = show(&mut s, &rs, vec![]);
    let p = out
        .shapes
        .iter()
        .find_map(|s| {
            if let Shape::Text(t) = &s.shape
                && t.galley.job.text == "A.exe"
            {
                Some(pos2(
                    s.clip_rect.right() - 10.,
                    t.galley.rect.translate(t.pos.to_vec2()).center().y,
                ))
            } else {
                None
            }
        })
        .unwrap();
    let click = |down| {
        vec![
            Event::PointerMoved(p),
            Event::PointerButton {
                pos: p,
                button: PointerButton::Primary,
                pressed: down,
                modifiers: Modifiers::NONE,
            },
        ]
    };
    show(&mut s, &rs, click(true));
    show(&mut s, &rs, click(false));
    assert_eq!(s.selected, Some(rs[0].key));
    show(&mut s, &rs, click(true));
    rs[0].name = "zzz.exe".into();
    show(&mut s, &rs, vec![]);
    show(&mut s, &rs, click(false));
    assert_ne!(s.selected, Some(rs[1].key));
}
#[test]
fn clicking_the_name_itself_selects_the_process() {
    let ctx = geometry_context(false);
    let mut s = Shell::default();
    let rs = [rows::tests::record(11293, 98, 0)];
    frame(&ctx, &mut s, &rs, vec![]);
    let (_, out) = frame(&ctx, &mut s, &rs, vec![]);
    let p = out
        .shapes
        .iter()
        .find_map(|v| {
            if let Shape::Text(t) = &v.shape
                && t.galley.job.text == rs[0].display_name
            {
                Some(t.galley.rect.translate(t.pos.to_vec2()).center())
            } else {
                None
            }
        })
        .unwrap();
    for pressed in [true, false] {
        frame(
            &ctx,
            &mut s,
            &rs,
            vec![
                Event::PointerMoved(p),
                Event::PointerButton {
                    pos: p,
                    pressed,
                    button: PointerButton::Primary,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
    }
    assert_eq!(s.selected, Some(rs[0].key));
}
#[test]
fn a_family_count_remains_legible_when_its_name_is_long() {
    let ctx = geometry_context(false);
    let mut s = Shell::default();
    let mut rs = [
        rows::tests::record(160, 100, 0),
        rows::tests::record(281, 200, 160),
    ];
    rs[0].display_name = "Очень длинное название фонового процесса ".repeat(10);
    frame(&ctx, &mut s, &rs, vec![]);
    let (_, out) = frame(&ctx, &mut s, &rs, vec![]);
    assert!(out.shapes.iter().any(|v|matches!(&v.shape,Shape::Text(t) if t.galley.job.text.ends_with("(2)")&&!t.galley.elided&&v.clip_rect.expand(1.).contains_rect(t.galley.rect.translate(t.pos.to_vec2())))));
}
#[test]
fn uac_state_is_a_text_column() {
    assert!(rows::Field::Extra(20).numeric() && !rows::Field::Extra(21).numeric());
}
#[test]
fn searching_reveals_results_in_collapsed_sections_and_preserves_the_browsing_layout() {
    let rs = [rows::tests::record(1573, 2, 0)];
    let mut s = TableState::new(false);
    s.grouped = true;
    s.closed[0] = true;
    assert!(s.listing(&rs, 1, "", false).position(rs[0].key).is_none());
    assert!(
        s.listing(&rs, 1, "1573", false)
            .position(rs[0].key)
            .is_some()
    );
    assert!(s.listing(&rs, 1, "", false).position(rs[0].key).is_none());
}
#[test]
fn unknown_priorities_stay_last() {
    let mut rs = [rows::tests::record(30, 2, 0), rows::tests::record(31, 3, 0)];
    rs[0].priority = Some(0x133);
    rs[1].priority = Some(0x20);
    let mut s = TableState::new(true);
    s.sort = rows::Field::Priority;
    s.descending = true;
    assert_eq!(s.list(&rs, "", true).position(rs[0].key), Some(1));
}
#[test]
fn the_selected_process_has_a_visible_focus_outline_when_its_list_owns_the_keyboard() {
    let ctx = geometry_context(false);
    let stroke = Stroke::new(1.75_f32, Color32::from_rgb(57, 44, 173));
    ctx.all_styles_mut(|s| s.visuals.selection.stroke = stroke);
    let rs = [rows::tests::record(9872, 130, 1)];
    let mut s = Shell {
        page: Page::Details,
        selected: Some(rs[0].key),
        ..Default::default()
    };
    frame(&ctx, &mut s, &rs, vec![]);
    ctx.memory_mut(|m| m.request_focus(Id::new(("tm-process-rows-focus", true))));
    let (_, o) = frame(&ctx, &mut s, &rs, vec![]);
    let inside = o
        .shapes
        .iter()
        .find_map(|v| {
            if let Shape::Text(t) = &v.shape
                && t.galley.job.text == rs[0].name
            {
                Some(t.galley.rect.translate(t.pos.to_vec2()).center())
            } else {
                None
            }
        })
        .unwrap();
    assert!(
        rectangles(&o)
            .any(|r| r.stroke == stroke && r.rect.width() > 280. && r.rect.contains(inside))
    );
}
#[test]
fn a_fresh_filter_starts_at_its_first_result_after_scrolling_a_long_list() {
    let ctx = geometry_context(false);
    let mut s = Shell {
        page: Page::Details,
        navigation_open: Some(false),
        ..Default::default()
    };
    let rs: Vec<_> = (1..=170)
        .map(|n| {
            let mut r = rows::tests::record(27000 + n, n.into(), 0);
            r.name = format!("{} {n:03}.exe", if n % 2 == 0 { "Zulu" } else { "Editor" });
            r.path = None;
            r
        })
        .collect();
    let p = pos2(315., 340.);
    let presented = |o: &FullOutput| {
        o.shapes.iter().any(|v|matches!(&v.shape,Shape::Text(t) if t.galley.job.text=="Editor 001.exe"&&v.clip_rect.intersects(t.galley.rect.translate(t.pos.to_vec2()))))
    };
    frame(&ctx, &mut s, &rs, vec![]);
    assert!(presented(&frame(&ctx, &mut s, &rs, vec![]).1));
    frame(
        &ctx,
        &mut s,
        &rs,
        vec![
            Event::PointerMoved(p),
            Event::MouseWheel {
                unit: MouseWheelUnit::Point,
                delta: vec2(0., -1550.),
                modifiers: Modifiers::NONE,
            },
        ],
    );
    for _ in 0..16 {
        frame(&ctx, &mut s, &rs, vec![]);
    }
    assert!(!presented(&frame(&ctx, &mut s, &rs, vec![]).1));
    s.query = "Editor".into();
    assert!(presented(&frame(&ctx, &mut s, &rs, vec![]).1));
}
#[test]
fn copying_one_selected_row_keeps_multiline_version_metadata_in_one_cell() {
    let ctx = geometry_context(false);
    let mut s = Shell {
        page: Page::Details,
        ..Default::default()
    };
    s.details.columns = vec![rows::Field::Name, rows::Field::Description];
    let mut r = rows::tests::record(23941, 10, 0);
    r.description = "line one\r\nline two\tend".into();
    s.selected = Some(r.key);
    let rs = [r];
    frame(&ctx, &mut s, &rs, vec![]);
    let (a, _) = frame(&ctx, &mut s, &rs, vec![Event::Copy]);
    assert!(
        matches!(a.as_slice(),[Action::Copy(text)] if text.lines().count()==1&&text.split('\t').count()==2)
    );
}
#[test]
fn collapsed_family_cpu_time_includes_measured_children_and_marks_partial_coverage() {
    let mut rs = [
        rows::tests::record(100, 2, 0),
        rows::tests::record(101, 3, 100),
        rows::tests::record(102, 4, 100),
    ];
    rs[0].cpu_ticks = Some(22 * 10_000_000);
    rs[1].cpu_ticks = Some(45 * 10_000_000);
    let list = TableState::new(false).list(&rs, "", false);
    let rows::Entry::Process { usage, .. } = &list.entries[list.position(rs[0].key).unwrap()]
    else {
        unreachable!()
    };
    assert_eq!(
        rows::cell(rows::Field::CpuTime, &rs[0], usage, false),
        "00:01:07*"
    );
}
#[test]
fn gpu_engine_sort_is_case_insensitive_like_the_other_text_columns() {
    let mut rs = [
        rows::tests::record(100, 4, 0),
        rows::tests::record(101, 5, 0),
    ];
    std::sync::Arc::make_mut(&mut rs[0].graphics).gpu.engine = Some("adapter A · Copy".into());
    std::sync::Arc::make_mut(&mut rs[1].graphics).gpu.engine = Some("Z chip".into());
    let mut table = TableState::new(true);
    table.sort_by(rows::Field::GpuEngine);
    assert_eq!(table.list(&rs, "", true).position(rs[0].key), Some(0));
}
#[test]
fn a_measured_npu_is_visible_in_the_process_inspector() {
    let ctx = geometry_context(false);
    let mut r = rows::tests::record(24973, 100, 1);
    std::sync::Arc::make_mut(&mut r.graphics).npu.percent = Some(42.);
    let mut s = Shell::default();
    s.processes.inspector = Some((r.key, false));
    let rs = [r];
    for _ in 0..2 {
        frame(&ctx, &mut s, &rs, vec![]);
    }
    let (_, out) = frame(&ctx, &mut s, &rs, vec![]);
    assert!(
        out.shapes
            .iter()
            .any(|v| matches!(&v.shape,Shape::Text(t) if t.galley.job.text=="42,0 %"))
    );
}
#[test]
fn tabbing_out_of_the_table_does_not_leave_delete_bound_to_a_background_row() {
    let ctx = geometry_context(false);
    let rs = [rows::tests::record(18733, 20, 0)];
    let mut s = Shell {
        selected: Some(rs[0].key),
        ..Default::default()
    };
    frame(&ctx, &mut s, &rs, vec![]);
    frame(&ctx, &mut s, &rs, vec![key(Key::Tab, Modifiers::NONE)]);
    assert!(ctx.memory(|m| m.focused().is_some()));
    let (a, _) = frame(&ctx, &mut s, &rs, vec![key(Key::Delete, Modifiers::NONE)]);
    assert!(a.is_empty());
}
#[test]
fn an_unmeasured_metric_does_not_receive_the_color_of_a_measured_idle_cell() {
    let ctx = geometry_context(false);
    let mut rs = [
        rows::tests::record(1453, 2, 0),
        rows::tests::record(1601, 4, 0),
    ];
    rs[0].name = "first".into();
    rs[0].display_name = "first".into();
    rs[1].display_name = "second".into();
    rs[0].memory = None;
    rs[1].memory = Some(0);
    let mut s = Shell::default();
    s.processes.columns = vec![rows::Field::Name, rows::Field::Memory];
    s.processes.sort = rows::Field::Name;
    frame(&ctx, &mut s, &rs, vec![]);
    let (_, out) = frame(&ctx, &mut s, &rs, vec![]);
    let fills = rectangles(&out)
        .filter(|r| r.fill == Color32::from_rgb(252, 249, 235) && r.rect.height() < 42.)
        .count();
    assert_eq!(fills, 1);
}
#[test]
fn changing_a_different_column_keeps_the_dragged_name_width() {
    let ctx = geometry_context(true);
    let mut s = Shell {
        page: Page::Details,
        navigation_open: Some(false),
        ..Default::default()
    };
    let rs = [rows::tests::record(4001, 10, 0)];
    let heading = |o: &FullOutput| {
        rectangles(o)
            .find(|r| r.fill == Colors::get(&ctx).hover && (r.rect.height() - 34.).abs() < 1.)
            .unwrap()
            .rect
    };
    frame(&ctx, &mut s, &rs, vec![]);
    let p = heading(&frame(&ctx, &mut s, &rs, vec![]).1).right_center();
    let q = p + vec2(210., 0.);
    let click = |pos, pressed| Event::PointerButton {
        pos,
        pressed,
        button: PointerButton::Primary,
        modifiers: Modifiers::NONE,
    };
    frame(
        &ctx,
        &mut s,
        &rs,
        vec![Event::PointerMoved(p), click(p, true)],
    );
    frame(&ctx, &mut s, &rs, vec![Event::PointerMoved(q)]);
    frame(&ctx, &mut s, &rs, vec![click(q, false)]);
    let width = heading(&frame(&ctx, &mut s, &rs, vec![]).1).width();
    s.details.columns.retain(|f| *f != rows::Field::User);
    frame(&ctx, &mut s, &rs, vec![]);
    assert!((heading(&frame(&ctx, &mut s, &rs, vec![]).1).width() - width).abs() < 1.);
}
#[test]
fn unreported_efficiency_is_not_an_explicitly_inactive_status() {
    let mut r = rows::tests::record(10, 1, 0);
    let missing = rows::cell(rows::Field::Status, &r, &rows::Usage::from_record(&r), true);
    r.efficiency = Some(false);
    assert_ne!(
        missing,
        rows::cell(rows::Field::Status, &r, &rows::Usage::from_record(&r), true)
    );
}
#[test]
fn a_known_read_only_status_does_not_sort_as_a_missing_measurement() {
    let mut rs = [rows::tests::record(2, 1, 0), rows::tests::record(8, 2, 0)];
    rs[1].observed_only = true;
    let mut s = TableState::new(true);
    s.sort = rows::Field::Status;
    for desc in [true, false] {
        s.descending = desc;
        assert_eq!(s.list(&rs, "", true).position(rs[1].key), Some(0));
    }
}
