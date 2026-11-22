use super::*;
use egui::{Context, Event, PointerButton, Pos2, Rect, Vec2};
const HEADERS: &[(&str, f32)] = &[
    ("Имя приложения", 300.0),
    ("Длинное название столбца", 180.0),
    ("Влияние на запуск", 130.0),
];
struct Layout {
    grip: Rect,
    first: Rect,
    last: Rect,
    panel: Rect,
    selection: Option<usize>,
}

fn frame(ctx: &Context, width: f32, events: Vec<Event>, sort: &mut Sort) -> Layout {
    let mut layout = None;
    let _ = ctx.run(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 260.0))),
            events,
            ..Default::default()
        },
        |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let panel = ui.available_rect_before_wrap();
                let id = ui.make_persistent_id("test-table");
                let rows = [Row {
                    key: 42,
                    cells: vec![
                        Cell::text("Процесс"),
                        Cell::unavailable("Нет данных об издателе."),
                        Cell::text("ABC"),
                    ],
                }];
                let selection = draw_sorted(ui, "test-table", HEADERS, &rows, sort, None, 150.0);
                layout = Some(Layout {
                    grip: ctx
                        .read_response(id.with(("divider", 0usize)))
                        .unwrap()
                        .rect,
                    first: ctx
                        .read_response(id.with(("heading", 0usize)))
                        .unwrap()
                        .rect,
                    last: ctx
                        .read_response(id.with(("heading", 2usize)))
                        .unwrap()
                        .rect,
                    panel,
                    selection,
                });
            });
        },
    );
    layout.unwrap()
}
fn press(pos: Pos2, pressed: bool) -> Vec<Event> {
    vec![
        Event::PointerMoved(pos),
        Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        },
    ]
}

#[test]
fn a_drag_resizes_columns_without_sorting_and_widths_follow_window_size() {
    let ctx = Context::default();
    let mut sort = Sort::default();
    let wide = frame(&ctx, 960.0, vec![], &mut sort);
    let gap = wide.panel.right() - wide.last.right();
    assert!((0.0..24.0).contains(&gap), "unused right edge: {gap}");
    let start = wide.grip.center();
    let end = start + Vec2::new(75.0, 0.0);
    frame(&ctx, 960.0, press(start, true), &mut sort);
    frame(&ctx, 960.0, vec![Event::PointerMoved(end)], &mut sort);
    frame(&ctx, 960.0, press(end, false), &mut sort);
    let resized = frame(&ctx, 960.0, vec![], &mut sort);
    assert!((resized.first.width() - wide.first.width() - 75.0).abs() < 2.0);
    assert!(!sort.descending, "drag must not click the sort header");
    let narrow = frame(&ctx, 620.0, vec![], &mut sort);
    assert!(narrow.first.width() < resized.first.width());
    assert!(narrow.last.right() <= narrow.panel.right() + 1.0);
    let again = frame(&ctx, 960.0, vec![], &mut sort);
    assert!((again.first.width() - resized.first.width()).abs() < 2.0);
    let heading = again.last.center();
    frame(&ctx, 960.0, press(heading, true), &mut sort);
    frame(&ctx, 960.0, press(heading, false), &mut sort);
    assert_eq!(sort.column, 2);
    let data = Pos2::new(again.first.left() + 25.0, again.first.bottom() + 14.0);
    frame(&ctx, 960.0, press(data, true), &mut sort);
    assert_eq!(
        frame(&ctx, 960.0, press(data, false), &mut sort).selection,
        Some(42)
    );
}

#[test]
fn narrow_table_scrolls_horizontally_to_reach_trailing_columns() {
    let ctx = Context::default();
    let mut sort = Sort::default();
    let before = frame(&ctx, 220.0, vec![], &mut sort);
    assert!(before.last.right() > before.panel.right());
    let pointer = before.first.center();
    frame(
        &ctx,
        220.0,
        vec![
            Event::PointerMoved(pointer),
            Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(-200.0, 0.0),
                modifiers: egui::Modifiers::NONE,
            },
        ],
        &mut sort,
    );
    let mut after = frame(&ctx, 220.0, vec![], &mut sort);
    for _ in 0..14 {
        after = frame(&ctx, 220.0, vec![], &mut sort);
    }
    assert!(after.last.right() < before.last.right() - 40.0);
}

#[test]
fn focused_row_outline_is_clipped_before_the_neighboring_pane() {
    let ctx = Context::default();
    let color = egui::Color32::from_rgb(43, 124, 87);
    ctx.all_styles_mut(|s| s.visuals.selection.stroke = egui::Stroke::new(2.0_f32, color));
    let mut pane = Rect::NOTHING;
    let mut frame = || {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(720., 340.))),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    (_, pane) = ui.allocate_space(Vec2::new(215., 180.));
                    let mut list = ui.new_child(egui::UiBuilder::new().max_rect(pane));
                    list.shrink_clip_rect(pane);
                    let rows = [Row {
                        key: 42,
                        cells: vec![Cell::text("A"), Cell::text("B"), Cell::text("C")],
                    }];
                    let focus_id = list.make_persistent_id("focused-table").with("rows");
                    ctx.memory_mut(|m| m.request_focus(focus_id));
                    draw_sorted(
                        &mut list,
                        "focused-table",
                        HEADERS,
                        &rows,
                        &mut Sort::default(),
                        Some(&42),
                        pane.height(),
                    );
                });
            },
        )
    };
    frame();
    let out = frame();
    let outline = out
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Rect(r) if r.stroke.color == color && r.rect.width() > pane.width() => {
                Some(r.rect.intersect(s.clip_rect))
            }
            _ => None,
        })
        .expect("focus outline of the horizontally scrollable row");
    assert!(
        pane.contains_rect(outline),
        "outline {outline:?} escapes viewport {pane:?}"
    );
}

#[test]
fn focused_divider_resizes_by_keyboard_and_stops_at_the_adjacent_minimum() {
    let ctx = Context::default();
    let mut sort = Sort::default();
    let initial = frame(&ctx, 960.0, vec![], &mut sort);
    let p = initial.grip.center();
    frame(&ctx, 960.0, press(p, true), &mut sort);
    frame(&ctx, 960.0, press(p, false), &mut sort);
    let key = |key| {
        vec![Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]
    };
    frame(&ctx, 960.0, key(egui::Key::ArrowRight), &mut sort);
    let grown = frame(&ctx, 960.0, vec![], &mut sort);
    assert!((grown.first.width() - initial.first.width() - 12.0).abs() < 2.0);
    frame(&ctx, 960.0, key(egui::Key::ArrowLeft), &mut sort);
    let back = frame(&ctx, 960.0, vec![], &mut sort);
    assert!((back.first.width() - initial.first.width()).abs() < 2.0);
    for _ in 0..50 {
        frame(&ctx, 960.0, key(egui::Key::ArrowRight), &mut sort);
    }
    let limit = frame(&ctx, 960.0, vec![], &mut sort);
    frame(&ctx, 960.0, key(egui::Key::ArrowRight), &mut sort);
    assert_eq!(
        frame(&ctx, 960.0, vec![], &mut sort).first.width(),
        limit.first.width()
    );
    assert_eq!(sort.column, 0);
    assert!(!sort.descending);
}

#[test]
fn unavailable_values_sort_after_known_text_in_both_directions() {
    let missing = Cell::unavailable("Нет данных об издателе.");
    let publisher = Cell::text("Microsoft");
    for descending in [false, true] {
        assert_eq!(missing.cmp(&publisher, descending), Ordering::Greater);
    }
}

#[test]
fn session_subtotals_distinguish_unknown_partial_and_measured_zero() {
    let make = |v: &[Option<f64>]| Cell::subtotal(v.iter().copied(), bytes);
    assert_eq!(make(&[None]).text, "—");
    assert_eq!(make(&[Some(0.)]).text, "0 Б");
    assert_eq!(make(&[Some(1024.), None]).text, "1,0 КиБ*");
    assert_eq!(make(&[Some(1024.), Some(0.)]).text, "1,0 КиБ");
    assert!(Cell::metric(Some(f64::NAN), percent).missing.is_some());
}

#[test]
fn inline_switch_targets_its_own_row_and_arrows_keep_identity_after_reorder() {
    let ctx = Context::default();
    let mut sort = Sort::default();
    let mut selected = None;
    let mut frame = |events: Vec<Event>, keys: [usize; 2], enabled: bool| {
        let mut state_header = Rect::NOTHING;
        let mut toggled = None;
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(620., 260.))),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let rows = keys.map(|k| Row {
                        key: k,
                        cells: vec![
                            Cell::text(k.to_string()),
                            Cell::state("Включено", true, enabled, "Изменить при входе"),
                        ],
                    });
                    let id = ui.make_persistent_id("switches");
                    let (s, t) = draw_interactive(
                        ui,
                        "switches",
                        &[("Имя", 200.), ("Состояние", 150.)],
                        &rows,
                        &mut sort,
                        selected.as_ref(),
                        180.,
                        Some(ContextMenu {
                            identity: |k| egui::Id::new(k),
                            show: &mut |_, _| {},
                        }),
                    );
                    selected = s.or(selected);
                    toggled = t;
                    state_header = ctx
                        .read_response(id.with(("heading", 1usize)))
                        .unwrap()
                        .rect;
                });
            },
        );
        (state_header, selected, toggled)
    };
    let (heading, _, _) = frame(vec![], [41, 72], true);
    let p = egui::pos2(heading.left() + 42., heading.bottom() + 14.);
    frame(press(p, true), [41, 72], true);
    let (_, s, t) = frame(press(p, false), [41, 72], true);
    assert_eq!((s, t), (Some(41), Some(41)));
    let arrow = Event::Key {
        key: egui::Key::ArrowUp,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    assert_eq!(frame(vec![arrow], [72, 41], true).1, Some(72));
    frame(press(p, true), [72, 41], false);
    assert_eq!(frame(press(p, false), [72, 41], false).2, None);
    frame(vec![], [72, 41], true);
    frame(press(p, true), [72, 41], true);
    frame(vec![], [41, 72], true);
    assert_eq!(
        frame(press(p, false), [41, 72], true).2,
        None,
        "refresh replaced the item under a held button"
    );
}
