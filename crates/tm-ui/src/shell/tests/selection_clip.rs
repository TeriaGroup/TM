use super::*;

fn text_clip(out: &FullOutput, label: &str) -> Rect {
    out.shapes
        .iter()
        .rev()
        .find_map(|s| match &s.shape {
            Shape::Text(t) if t.galley.job.text == label => Some(s.clip_rect),
            _ => None,
        })
        .unwrap()
}

fn button(pos: Pos2, pressed: bool) -> Vec<Event> {
    vec![
        Event::PointerMoved(pos),
        Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        },
    ]
}

/// Exercise row selection with the actual scroll area, not just the row painter:
/// a partial first row and the sortable header are adjacent paint AND hit targets.
#[test]
fn selecting_a_partially_visible_process_never_paints_over_the_column_header() {
    let records: Vec<_> = (0..36)
        .map(|i| {
            let mut r = rows::tests::record(17500 + i, 100 + u64::from(i), 0);
            r.name = format!("Editor {i:02}.exe");
            r.display_name = r.name.clone();
            r.cpu = Some(0.);
            r.path = None;
            r
        })
        .collect();
    for (page, scale) in [(Page::Processes, 1.), (Page::Details, 1.5)] {
        let ctx = geometry_context(true);
        tm_fluent::SystemLook::default().install(&ctx);
        let mut shell = Shell {
            page,
            ..Default::default()
        };
        shell.processes.sort = rows::Field::Name;
        shell.processes.descending = false;
        let draw = |shell: &mut Shell, events| {
            ctx.begin_pass(geometry_input(scale, events));
            shell.show(&ctx, &records, 1, Default::default(), |_, _, _| ());
            ctx.end_pass()
        };
        draw(&mut shell, vec![]);
        // The header's fitted name label is clipped exactly at its bottom.
        let title = text_clip(&draw(&mut shell, vec![]), "Имя");
        let edge = title.bottom();
        let pos = pos2(title.center().x, edge + 12.);
        draw(
            &mut shell,
            vec![
                Event::PointerMoved(pos),
                Event::MouseWheel {
                    unit: MouseWheelUnit::Point,
                    delta: vec2(0., -12.),
                    modifiers: Modifiers::NONE,
                },
            ],
        );
        let fill = Colors::get(&ctx).selected;
        let selection = |out: &FullOutput| {
            out.shapes.iter().find_map(|s| match &s.shape {
                Shape::Rect(r) if r.fill == fill && r.rect.intersect(s.clip_rect).contains(pos) => {
                    Some(r.rect.intersect(s.clip_rect))
                }
                _ => None,
            })
        };
        // Let the wheel gesture settle before the independent press/release.
        for _ in 0..20 {
            draw(&mut shell, vec![]);
        }
        let before = draw(&mut shell, vec![]);
        assert!(selection(&before).is_none());
        draw(&mut shell, button(pos, true));
        draw(&mut shell, button(pos, false));
        assert_eq!(shell.selected, Some(records[0].key));
        let focus = Id::new(("tm-process-rows-focus", page == Page::Details));
        assert!(ctx.memory(|m| m.has_focus(focus)));
        for focused in [true, false] {
            if !focused {
                ctx.memory_mut(|m| m.surrender_focus(focus));
            }
            let out = draw(&mut shell, vec![]);
            assert_eq!(
                text_clip(&out, "Имя"),
                title,
                "selecting a process must not move the header"
            );
            let visible =
                selection(&out).expect("selected fill must remain visible under the header");
            assert!(
                visible.top() >= edge - 0.01,
                "{page:?}, {scale}×, focus {focused}: row fill {visible:?} crosses header edge {edge}"
            );
        }
        if page == Page::Processes {
            // A different app is selected lower in the list. The dark CPU cell of
            // the partial first row must not leave a stripe in the header either.
            let other = text_clip(&before, &records[2].display_name).center();
            for pressed in [true, false] {
                draw(&mut shell, button(other, pressed));
            }
            assert_eq!(shell.selected, Some(records[2].key));
            let out = draw(&mut shell, vec![]);
            let cpu = pos2(text_clip(&out, "ЦП").center().x, pos.y);
            let fill = out
                .shapes
                .iter()
                .rev()
                .find_map(|s| match &s.shape {
                    Shape::Rect(r)
                        if r.fill.a() != 0
                            && r.rect.height() < 40.
                            && r.rect.intersect(s.clip_rect).contains(cpu) =>
                    {
                        Some(r.rect.intersect(s.clip_rect))
                    }
                    _ => None,
                })
                .expect("a measured CPU cell at the top of the list");
            assert!(
                fill.top() >= edge - 0.01,
                "CPU fill {fill:?} crosses header edge {edge}"
            );
        }
        // Even the last two points of the header belong to the sort button.
        let above = pos2(pos.x, edge - 1.5);
        for pressed in [true, false] {
            draw(&mut shell, button(above, pressed));
        }
        let state = if page == Page::Details {
            &shell.details
        } else {
            &shell.processes
        };
        assert!(state.descending, "{page:?}: row stole a header sort click");
    }
}
