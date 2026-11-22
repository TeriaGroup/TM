use egui::{
    Id, Response, TextEdit, Ui,
    accesskit::{Action, ActionData},
    text::{CCursor, CCursorRange},
};

/// A named single-line search input with Windows UIA ValuePattern support.
/// Apply the same string model before layout, so the text, cursor and matches
/// agree in the frame that handles the accessibility request.
pub fn search_field(
    ui: &mut Ui,
    id: Id,
    text: &mut String,
    name: &str,
    draw: impl FnOnce(&mut Ui, TextEdit<'_>) -> Response,
) -> Response {
    let enabled = ui.is_enabled() && ui.memory(|m| m.is_above_modal_layer(ui.layer_id()));
    let mut changed = false;
    ui.input_mut(|input| {
        input.consume_accesskit_action_requests(id, |r| {
            if r.action != Action::SetValue {
                return false;
            }
            if enabled && let Some(ActionData::Value(v)) = &r.data {
                let v = v.replace("\r\n", " ").replace(['\r', '\n'], " ");
                if v != *text {
                    *text = v;
                    changed = true;
                }
            }
            true
        })
    });
    if changed && let Some(mut state) = TextEdit::load_state(ui.ctx(), id) {
        state
            .cursor
            .set_char_range(Some(CCursorRange::one(CCursor::new(text.chars().count()))));
        state.store(ui.ctx(), id);
    }
    let mut response = draw(ui, TextEdit::singleline(text).id(id));
    if changed {
        response.mark_changed();
    }
    ui.ctx().accesskit_node_builder(id, |n| {
        n.set_label(name);
        if enabled {
            n.add_action(Action::SetValue);
        }
    });
    response
}
