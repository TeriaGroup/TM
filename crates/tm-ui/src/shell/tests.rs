use super::*;
mod branches;
mod diagnostics;
mod fluent;
mod regression;
mod selection_clip;
mod snapshot_routes;
mod viewport_matrix;
mod workspace;

#[test]
fn screenshot_spare_width_and_measurements() {
    for dark in [false, true] {
        let ctx = Context::default();
        crate::fonts(&ctx);
        ctx.set_theme(if dark {
            ThemePreference::Dark
        } else {
            ThemePreference::Light
        });
        let mut s = Shell {
            navigation_open: Some(false),
            ..Default::default()
        };
        let mut r = rows::tests::record(17001, 1, 0);
        r.name = "Steam Client WebHelper.exe".into();
        r.display_name = r.name.clone();
        r.path = None;
        r.memory = Some(922 * 1048576 + 314573);
        let records = [r];
        for w in [1280., 1600., 1920.] {
            for dpi in [1., 1.25, 1.5, 2.] {
                let mut result = (f32::INFINITY, true, true);
                for _ in 0..3 {
                    let mut i = geometry_input(dpi, vec![]);
                    i.screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(w, 768.)));
                    ctx.begin_pass(i);
                    s.show(
                        &ctx,
                        &records,
                        1,
                        Default::default(),
                        |_, _, _| unreachable!(),
                    );
                    result = (f32::INFINITY, true, true);
                    for v in ctx.end_pass().shapes {
                        if let Shape::Text(t) = v.shape {
                            let bounds = t.galley.rect.translate(t.pos.to_vec2());
                            if t.galley.job.text == "Сеть" {
                                result.0 = w - bounds.right();
                            }
                            let cut = t.galley.elided
                                || bounds.left() < v.clip_rect.left() - 1.
                                || bounds.right() > v.clip_rect.right() + 1.;
                            if t.galley.job.text.contains("922,3") {
                                result.1 = cut;
                                if cut {
                                    eprintln!(
                                        "memory bounds {bounds:?} vs {:?}, origin {:?}, elided {}",
                                        v.clip_rect, t.pos, t.galley.elided
                                    );
                                }
                            }
                            if t.galley.job.text == records[0].name {
                                result.2 = cut;
                            }
                        }
                    }
                }
                if dpi == 1. && !dark {
                    eprintln!(
                        "viewport {w}: margin {:.2} pt, memory clipped {}, name clipped {}",
                        result.0, result.1, result.2
                    );
                }
                assert!(
                    (0.0..45.).contains(&result.0) && !result.1 && !result.2,
                    "{dark} {w} {dpi}: right margin / memory / name {result:?}"
                );
            }
        }
    }
}

#[test]
fn efficiency_leaves_use_the_family_status_and_actions_only_target_individual_rows() {
    for dark in [false, true] {
        let ctx = geometry_context(dark);
        ctx.style_mut(|s| {
            s.interaction.tooltip_delay = 0.0;
            s.interaction.show_tooltips_only_when_still = false;
        });
        let mut shell = Shell {
            page: Page::Processes,
            navigation_open: Some(false),
            ..Default::default()
        };
        shell.processes.grouped = true;
        let mut root = rows::tests::record(12001, 10, 0);

        root.efficiency = Some(false);
        let mut child = rows::tests::record(12002, 20, root.key.pid);

        child.efficiency = Some(true);
        let parent_key = root.key;
        let child_key = child.key;
        let data = [root, child];
        let frame = |shell: &mut Shell, t: f64, events: Vec<Event>| {
            let mut input = geometry_input(1.0, events);
            input.time = Some(t);
            ctx.begin_pass(input);
            let actions = shell.show(&ctx, &data, 1, Default::default(), |_, _, _| unreachable!());
            (actions, ctx.end_pass())
        };
        let ink = if dark {
            Color32::from_rgb(101, 203, 79)
        } else {
            Colors::new(false).green
        };
        let marks = |out: &FullOutput| {
            out.shapes
                .iter()
                .filter_map(|s| {
                    if let Shape::Path(p) = &s.shape
                        && matches!(&p.stroke.color,egui::epaint::ColorMode::Solid(c) if *c==ink)
                    {
                        Some((s.shape.visual_bounding_rect(), s.clip_rect))
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>()
        };
        frame(&mut shell, 0.0, vec![]);
        let (_, out) = frame(&mut shell, 0.1, vec![]);
        let group = marks(&out);
        assert_eq!(
            group.len(),
            4,
            "two leaf outlines and two veins in a single family row"
        );
        let (bounds, cell) = group
            .iter()
            .fold((Rect::NOTHING, group[0].1), |(r, c), (leaf, _)| {
                (r.union(*leaf), c)
            });
        assert!(
            (cell.right() - bounds.right() - 10.0).abs() < 2.0,
            "{cell:?} vs {bounds:?}"
        );
        frame(&mut shell, 0.2, vec![Event::PointerMoved(bounds.center())]);
        let (_, group_tooltip) = frame(&mut shell, 1.0, vec![]);
        let text = |output: &FullOutput, needle: &str| {
            output
                .shapes
                .iter()
                .any(|s| matches!(&s.shape,Shape::Text(t) if t.galley.job.text.contains(needle)))
        };
        assert!(text(&group_tooltip, "дочерних процессов"));
        shell.selected = Some(parent_key);
        let (actions, _) = frame(&mut shell, 1.1, vec![key(Key::V, Modifiers::ALT)]);
        assert!(!actions.iter().any(|a| matches!(a, Action::Efficiency(..))));
        shell.processes.toggle_family(parent_key);
        shell.selected = Some(child_key);
        let (actions, out) = frame(&mut shell, 1.3, vec![key(Key::V, Modifiers::ALT)]);
        assert!(
            actions
                .iter()
                .any(|a| matches!(a,Action::Efficiency(k,false) if *k==child_key))
        );
        let leaves = marks(&out);
        assert_eq!(leaves.len(), 8);
        let child_point = leaves
            .iter()
            .max_by(|a, b| a.0.center().y.total_cmp(&b.0.center().y))
            .unwrap()
            .0
            .center();
        frame(&mut shell, 1.42, vec![Event::PointerMoved(pos2(2., 2.))]);
        frame(&mut shell, 1.46, vec![]);
        frame(&mut shell, 1.5, vec![Event::PointerMoved(child_point)]);
        frame(&mut shell, 1.8, vec![]);
        let (_, child_tooltip) = frame(&mut shell, 2.0, vec![]);
        let individual = rows::EfficiencyStatus::Process.tooltip().unwrap();
        assert!(text(&child_tooltip, individual));
        shell.page = Page::Details;
        shell.selected = Some(parent_key);
        let (actions, _) = frame(&mut shell, 2.1, vec![key(Key::V, Modifiers::ALT)]);
        assert!(
            actions
                .iter()
                .any(|a| matches!(a,Action::Efficiency(k,true) if *k==parent_key))
        );
    }
}

fn key(key: Key, modifiers: Modifiers) -> Event {
    Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: false,
        modifiers,
    }
}

#[test]
fn app_shortcuts_and_page_dispatch_follow_the_shell_entry_point() {
    // Exercise event routing without creating a native window or taking a screenshot.
    let ctx = Context::default();
    let mut fonts = FontDefinitions::default();
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    fonts
        .families
        .insert(FontFamily::Name("icons".into()), fallback);
    ctx.set_fonts(fonts);
    let mut shell = Shell::default();
    let frame = |shell: &mut Shell, events: Vec<Event>, expected: Option<Page>| {
        ctx.begin_pass(RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 650.0))),
            events,
            ..Default::default()
        });
        let mut visited = None;
        let actions = shell.show(&ctx, &[], 0, Default::default(), |page, _, _| {
            visited = Some(page)
        });
        let _ = ctx.end_pass();
        assert_eq!(visited, expected);
        actions
    };
    assert!(matches!(
        frame(&mut shell, vec![key(Key::N, Modifiers::ALT)], None).as_slice(),
        [Action::Run]
    ));
    frame(&mut shell, vec![key(Key::F, Modifiers::CTRL)], None);
    frame(&mut shell, vec![Event::Text("Браузер".into())], None);
    assert_eq!(shell.query, "Браузер");
    frame(
        &mut shell,
        vec![key(Key::Num4, Modifiers::ALT)],
        Some(Page::Startup),
    );
    assert!(shell.query.is_empty());
    frame(
        &mut shell,
        vec![key(Key::F, Modifiers::CTRL)],
        Some(Page::Startup),
    );
    frame(
        &mut shell,
        vec![Event::Text("FACEIT".into())],
        Some(Page::Startup),
    );
    frame(&mut shell, vec![key(Key::Num1, Modifiers::ALT)], None);
    assert_eq!(shell.query, "Браузер");
    frame(&mut shell, vec![key(Key::Escape, Modifiers::NONE)], None);
    assert!(shell.query.is_empty());
    frame(
        &mut shell,
        vec![key(Key::Num4, Modifiers::ALT)],
        Some(Page::Startup),
    );
    assert_eq!(shell.query, "FACEIT");
    for page in [
        Page::Performance,
        Page::History,
        Page::Startup,
        Page::Users,
        Page::Services,
        Page::Settings,
    ] {
        shell.page = page;
        frame(&mut shell, Vec::new(), Some(page));
    }
}

#[test]
fn table_key_navigation_and_end_target_follow_identity_after_sort() {
    let ctx = Context::default();
    let mut fonts = FontDefinitions::default();
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    fonts
        .families
        .insert(FontFamily::Name("icons".into()), fallback);
    ctx.set_fonts(fonts);
    let mut shell = Shell {
        page: Page::Details,
        ..Default::default()
    };
    let create = |id: u32, name: &str| Record {
        observed_only: false,
        activity: Default::default(),
        key: ProcessKey {
            pid: id,
            created_at: Some(id as u64),
        },
        parent: 0,
        name: name.into(),
        display_name: name.into(),
        path: None,
        group: tm_windows::details::Group::Background,
        user: String::new(),
        session: 0,
        threads: 1,
        handles: None,
        cpu: None,
        memory: None,
        disk_bps: None,
        disk_delta: None,
        network_bps: None,
        efficiency: None,
        priority: None,
        description: String::new(),
        cpu_ticks: None,
        sample_seconds: None,
        extra: Default::default(),
        graphics: Default::default(),
        publisher: String::new(),
    };
    let mut records = [create(12001, "beta"), create(12002, "alpha")];
    let mut snapshot = 0;
    let mut frame = |rows: &[Record], e: Event| {
        ctx.begin_pass(RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 650.0))),
            events: vec![e],
            ..Default::default()
        });
        snapshot += 1;
        let actions = shell.show(
            &ctx,
            rows,
            snapshot,
            Default::default(),
            |_, _, _| unreachable!(),
        );
        let _ = ctx.end_pass();
        actions
    };
    frame(&records, key(Key::ArrowDown, Modifiers::NONE));
    assert!(matches!(frame(&records,Event::Copy).as_slice(),[Action::Copy(s)] if !s.is_empty()));
    records[0].name = "a".into();
    let target = records[1].key;
    assert!(
        matches!(frame(&records,key(Key::Delete,Modifiers::NONE)).as_slice(),[Action::End(k)] if *k==target)
    );
    records[1].key.created_at = Some(999999);
    assert!(frame(&records, key(Key::Delete, Modifiers::NONE)).is_empty());
}

fn geometry_context(dark: bool) -> Context {
    let ctx = Context::default();
    ctx.set_visuals(if dark {
        Visuals::dark()
    } else {
        Visuals::light()
    });
    let mut fonts = FontDefinitions::default();
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    fonts
        .families
        .insert(FontFamily::Name("icons".into()), fallback);
    ctx.set_fonts(fonts);
    ctx
}
#[test]
fn resource_inspector_opens_from_table_and_never_retargets_a_recycled_pid() {
    let ctx = geometry_context(true);
    let mut shell = Shell {
        navigation_open: Some(false),
        ..Default::default()
    };
    let mut records = [
        rows::tests::record(21001, 10, 0),
        rows::tests::record(21002, 20, 21001),
    ];
    let original = records[0].key;
    let mut generation = 0;
    let mut frame = |shell: &mut Shell, records: &[Record], events: Vec<Event>| {
        ctx.begin_pass(geometry_input(1., events));
        generation += 1;
        let actions = shell.show(
            &ctx,
            records,
            generation,
            Default::default(),
            |_, _, _| unreachable!(),
        );
        let _ = ctx.end_pass();
        assert!(actions.is_empty());
    };
    frame(&mut shell, &records, vec![]);
    frame(
        &mut shell,
        &records,
        vec![key(Key::ArrowDown, Modifiers::NONE)],
    );
    assert_eq!(shell.selected, Some(original));
    frame(&mut shell, &records, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(shell.processes.inspector, Some((original, true)));
    records[0].key.created_at = Some(300);
    frame(
        &mut shell,
        &records,
        vec![key(Key::Delete, Modifiers::NONE)],
    );
    assert_eq!(shell.processes.inspector, Some((original, true)));
    frame(
        &mut shell,
        &records,
        vec![key(Key::Escape, Modifiers::NONE)],
    );
    assert_eq!(shell.processes.inspector, None);
}
#[test]
fn gpu_and_vram_headers_fit_the_initial_view_at_774_points_with_sidebar() {
    let ctx = geometry_context(true);
    let mut shell = Shell {
        navigation_open: Some(true),
        ..Default::default()
    };
    let mut records = [rows::tests::record(21005, 10, 0)];
    std::sync::Arc::make_mut(&mut records[0].graphics)
        .gpu
        .dedicated = Some(384 << 20);
    let frame = |s: &mut Shell| {
        let mut input = geometry_input(1., vec![]);
        input.screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(774., 500.)));
        ctx.begin_pass(input);
        s.show(
            &ctx,
            &records,
            1,
            Default::default(),
            |_, _, _| unreachable!(),
        );
        ctx.end_pass()
    };
    frame(&mut shell);
    let out = frame(&mut shell);
    for header in ["GPU", "Видеопамять"] {
        assert!(out.shapes.iter().any(|s|matches!(&s.shape,Shape::Text(t) if t.galley.job.text==header && !t.galley.elided && t.pos.x+t.galley.size().x<=s.clip_rect.right()+1. && t.pos.x+t.galley.size().x<=774.)),"unreachable {header}");
    }
    assert!(out.shapes.iter().any(|s|matches!(&s.shape,Shape::Text(t) if t.galley.job.text=="Видеопамять: на GPU — · по процессам 384,0 МиБ")), "adapter and process memory need distinct labels even when one reading is unavailable");
}

fn geometry_input(scale: f32, events: Vec<Event>) -> RawInput {
    let mut input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1080.0, 680.0))),
        events,
        ..Default::default()
    };
    input
        .viewports
        .entry(ViewportId::ROOT)
        .or_default()
        .native_pixels_per_point = Some(scale);
    input
}

fn rectangles(output: &FullOutput) -> impl Iterator<Item = &egui::epaint::RectShape> {
    output.shapes.iter().filter_map(|s| {
        if let Shape::Rect(r) = &s.shape {
            Some(r)
        } else {
            None
        }
    })
}

#[test]
fn chrome_covers_the_content_curve_and_performance_body_meets_the_toolbar() {
    for dark in [false, true] {
        let ctx = geometry_context(dark);
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let mut shell = Shell {
                page: Page::Performance,
                ..Default::default()
            };
            let mut body = Rect::NOTHING;
            ctx.begin_pass(geometry_input(scale, vec![]));
            shell.show(&ctx, &[], 1, Default::default(), |_, ui, _| {
                body = ui.available_rect_before_wrap()
            });
            let screen = ctx.screen_rect();
            let out = ctx.end_pass();
            let colors = Colors::new(dark);
            let chrome = rectangles(&out)
                .position(|r| r.rect == screen && r.fill == colors.chrome)
                .expect("opaque shell background");
            let surface = rectangles(&out)
                .position(|r| r.fill == colors.surface && r.corner_radius.nw == 8)
                .expect("content surface");
            assert!(chrome < surface);
            let panel = rectangles(&out).nth(surface).unwrap();
            assert!((panel.stroke.width * scale - 1.0).abs() < 0.01);
            assert!(panel.rect.right() > screen.right() && panel.rect.bottom() > screen.bottom());
            let rule = rectangles(&out)
                .find(|r| {
                    r.fill == colors.border && r.rect.width() > 500.0 && r.rect.height() < 1.1
                })
                .expect("toolbar rule");
            assert!((rule.rect.height() * scale - 1.0).abs() < 0.02);
            assert!(
                (rule.rect.bottom() - body.top()).abs() * scale <= 0.55,
                "scale={scale} body={body:?} rule={:?}",
                rule.rect
            );
            assert!((body.left() - rule.rect.left()).abs() < 0.02);
        }
    }
}

#[test]
fn dragging_a_real_table_separator_reveals_a_long_process_name() {
    let ctx = geometry_context(true);
    let mut shell = Shell {
        page: Page::Details,
        navigation_open: Some(false),
        ..Default::default()
    };
    let mut r = super::rows::tests::record(12345, 44, 0);
    r.name = "Long process name with an additional component and build identifier.exe".into();
    r.path = None;
    let rows = [r];
    let mut frame = |events| {
        ctx.begin_pass(geometry_input(1.0, events));
        shell.show(&ctx, &rows, 1, Default::default(), |_, _, _| unreachable!());
        ctx.end_pass()
    };
    let get_width = |out: &FullOutput| {
        rectangles(out)
            .find(|r| r.fill == Colors::get(&ctx).hover && (r.rect.height() - 34.0).abs() < 1.0)
            .unwrap()
            .rect
    };
    frame(vec![]);
    let before = frame(vec![]);
    let initial = get_width(&before);
    let p = initial.right_center();
    let q = p + vec2(240.0, 0.0);
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    frame(vec![Event::PointerMoved(p), button(p, true)]);
    frame(vec![Event::PointerMoved(q)]);
    frame(vec![button(q, false)]);
    let after = frame(vec![]);
    assert!(get_width(&after).width() > initial.width() + 180.0);
    let name_elided = |out: &FullOutput| {
        out.shapes.iter().find_map(|s| {
            if let Shape::Text(t) = &s.shape {
                (t.galley.job.text == rows[0].name).then_some(t.galley.elided)
            } else {
                None
            }
        })
    };
    assert_eq!(name_elided(&before), Some(true));
    assert_eq!(name_elided(&after), Some(false));
}
