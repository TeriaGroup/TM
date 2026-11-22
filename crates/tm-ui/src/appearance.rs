mod caption;

pub(crate) use caption::NativeCaption;
use eframe::egui::{self, Ui};
use std::{hash::Hash, time::Duration};
pub use tm_fluent::section;
pub fn set_density(ctx: &egui::Context, dense: bool) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::new("dense-tables"), dense));
}
pub fn row_height(ui: &Ui) -> f32 {
    let dense = ui
        .data(|d| d.get_temp::<bool>(egui::Id::new("dense-tables")))
        .unwrap_or(false);
    ui.text_style_height(&egui::TextStyle::Body) + (if dense { 6. } else { 12. })
}
/// At high zoom the toolbar can otherwise consume the entire visible page.
/// Give nested lists a finite working height, and let the enclosing page scroll.
pub fn short_page<R>(
    ui: &mut Ui,
    id: impl Hash,
    min_height: f32,
    body: impl FnOnce(&mut Ui) -> R,
) -> R {
    if ui.available_height() >= min_height {
        return body(ui);
    }
    egui::ScrollArea::vertical()
        .id_salt(id)
        .scroll_source(table_scroll_source(ui))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_max_height(min_height);
            body(ui)
        })
        .inner
}
/// On desktop a mouse press selects a row. Panning the table with that same
/// press can move the row before release, particularly after a quick pointer move.
pub fn table_scroll_source(ui: &Ui) -> egui::scroll_area::ScrollSource {
    egui::scroll_area::ScrollSource {
        drag: ui.input(|i| i.any_touches() || !i.pointer.has_pointer()),
        ..Default::default()
    }
}
/// winit delivers the Windows clipboard shortcut as Copy, not Key::C.
pub fn take_copy(ctx: &egui::Context) -> bool {
    ctx.input_mut(|i| {
        let n = i.events.len();
        i.events.retain(|e| !matches!(e, egui::Event::Copy));
        i.consume_key(egui::Modifiers::CTRL, egui::Key::C) || n != i.events.len()
    })
}
pub fn copy_button(ui: &mut Ui, salt: impl Hash, title: &str, make: impl FnOnce() -> String) {
    let id = ui.make_persistent_id(("copy-feedback", salt));
    let now = ui.input(|i| i.time);
    let copied = ui.data(|d| d.get_temp::<f64>(id)).is_some_and(|t| now < t);
    let width = [title, "Скопировано"]
        .into_iter()
        .map(|s| {
            ui.painter()
                .layout_no_wrap(
                    s.into(),
                    egui::TextStyle::Button.resolve(ui.style()),
                    ui.visuals().text_color(),
                )
                .size()
                .x
        })
        .fold(0., f32::max)
        + 2. * ui.spacing().button_padding.x;
    if ui
        .add(
            egui::Button::new(if copied {
                "Скопировано"
            } else {
                title
            })
            .min_size(egui::vec2(width, 28.)),
        )
        .clicked()
    {
        ui.ctx().copy_text(make());
        ui.data_mut(|d| d.insert_temp(id, now + 1.5));
        ui.ctx().request_repaint_after(Duration::from_millis(1510));
    }
}
