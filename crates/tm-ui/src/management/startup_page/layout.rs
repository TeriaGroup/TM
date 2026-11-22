use eframe::egui::{self, Rect, Ui};

/// The two scroll views need finite viewports, even inside the page's outer scroll area.
/// Keep their IDs and geometry independent of the selected row and its description.
pub(super) fn panes(ui: &mut Ui, viewport_bottom: f32) -> (Ui, Ui) {
    let width = ui.available_width();
    let wide = width >= 1050.;
    let gap = if wide { 16. } else { 8. };
    let min_list = crate::management::table::HEADER_HEIGHT + 4. * crate::appearance::row_height(ui);
    let min_details = 84.;
    let height = (viewport_bottom - ui.next_widget_position().y).max(if wide {
        min_list
    } else {
        min_list + gap + min_details
    });
    let (_, area) = ui.allocate_space(egui::vec2(width, height));
    let (mut list, mut details) = (area, area);
    if wide {
        details.min.x = area.right() - (width * 0.30).clamp(310., 420.);
        list.max.x = details.left() - gap;
    } else {
        let usable = height - gap;
        list.max.y =
            area.top() + (usable * 0.60).clamp(min_list, (usable - min_details).max(min_list));
        details.min.y = list.bottom() + gap;
    }
    let mut child = |id, rect: Rect| {
        let mut pane = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(id)
                .max_rect(rect)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        pane.shrink_clip_rect(rect);
        pane
    };
    (
        child("startup-list-pane", list),
        child("startup-details-pane", details),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::management::table::{self, Cell, Row, Sort};
    use egui::{CentralPanel, Context, Event, Pos2, Rect, vec2};

    #[test]
    fn startup_rows_remain_clickable_below_the_first_row_and_clear_of_details_after_resize() {
        let ctx = Context::default();
        let rows: Vec<_> = (0..60)
            .map(|key| Row {
                key,
                cells: vec![Cell::text(format!("Entry {key}")), Cell::text("Publisher")],
            })
            .collect();
        let mut selected = None;
        let mut frame = |width: f32, events: Vec<Event>| {
            let (mut table, mut detail, mut header) = (Rect::NOTHING, Rect::NOTHING, Rect::NOTHING);
            let mut row_height = 0.;
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 680.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().show(ctx, |ui| {
                        egui::ScrollArea::vertical()
                            .auto_shrink([false, false])
                            .show_viewport(ui, |ui, viewport| {
                                let bottom = ui.next_widget_position().y + viewport.height();
                                ui.add_space(94.);
                                let (mut list, mut details) = panes(ui, bottom);
                                row_height = crate::appearance::row_height(&list);
                                let h = list.available_height();
                                let id = list.make_persistent_id("startup-list");
                                selected = table::draw_sorted(
                                    &mut list,
                                    "startup-list",
                                    &[("Name", 265.), ("Publisher", 174.)],
                                    &rows,
                                    &mut Sort::default(),
                                    selected.as_ref(),
                                    h,
                                )
                                .or(selected);
                                table = ctx.read_response(id.with("rows")).unwrap().interact_rect;
                                header = ctx
                                    .read_response(id.with(("heading", 0usize)))
                                    .unwrap()
                                    .interact_rect;
                                detail = details
                                    .add(egui::Label::new("Path and command ".repeat(120)).wrap())
                                    .interact_rect;
                            });
                    });
                },
            );
            (header, table, detail, row_height, selected)
        };
        let click = |p: Pos2, pressed| {
            vec![
                Event::PointerMoved(p),
                Event::PointerButton {
                    pos: p,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        };
        for (width, row) in [(1280., 5), (720., 7), (1320., 8)] {
            let (header, table, detail, line, _) = frame(width, vec![]);
            let p = egui::pos2(
                header.center().x,
                header.bottom() + (row as f32 + 0.5) * line,
            );
            assert!(
                table.contains(p),
                "row {row} at {p:?} outside table {table:?} at width {width}"
            );
            if width > 1000. {
                assert!(table.right() <= detail.left());
            } else {
                assert!(table.bottom() <= detail.top());
            }
            frame(width, click(p, true));
            assert_eq!(frame(width, click(p, false)).4, Some(row));
            // Clicking directly on the adjacent inspector must not select a table row.
            frame(width, click(detail.center(), true));
            assert_eq!(frame(width, click(detail.center(), false)).4, Some(row));
        }
    }
}
