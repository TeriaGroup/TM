use super::{Choice, Editor, Request, Target, describe, list_height};
use eframe::egui::{self, Checkbox, Ui};
use tm_windows::details::affinity::Core;
use tm_windows::i18n::tr;

impl Editor {
    pub(super) fn show(&mut self, ui: &mut Ui, start: f32, height: f32, choice: &mut Choice) {
        let editable = self.data.read_only.is_none();
        let baseline = format!("Текущая маска: {}", describe(self.data.current));
        ui.add(egui::Label::new(&baseline).truncate())
            .on_hover_text(&baseline);
        if self.data.multiple_system_groups {
            if self.data.groups.len() > 1 {
                ui.add_enabled_ui(editable, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        let label = ui.label(tr("Группа ЦП:"));
                        let mut id = self.draft.group;
                        egui::ComboBox::from_id_salt(("affinity-group", self.data.target))
                            .selected_text(id.to_string())
                            .show_ui(ui, |ui| {
                                for g in &self.data.groups {
                                    ui.selectable_value(&mut id, g.id, g.id.to_string());
                                }
                            })
                            .response
                            .labelled_by(label.id);
                        self.select_group(id);
                    })
                });
            }
            if matches!(self.data.target, Target::Thread(_)) {
                ui.weak(tr("Показана маска основной группы. Применение закрепит поток в одной выбранной группе."));
            }
        }
        let allowed = self.data.group(self.draft.group).unwrap().available;
        let all_label = if self.data.multiple_system_groups {
            "Все доступные ЦП группы"
        } else {
            "Все доступные ЦП"
        };
        ui.add_enabled_ui(editable, |ui| {
            if let Some(on) = toggle(ui, all_label, self.draft.mask, allowed) {
                self.mask(allowed, on);
            }
        });
        let room = list_height(ui, start, height);
        egui::ScrollArea::vertical()
            .id_salt(("core-selection", self.data.target, self.draft.group))
            .min_scrolled_height(room.min(ui.spacing().interact_size.y))
            .max_height(room)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                let mut change = None;
                ui.add_enabled_ui(editable, |ui| {
                    for core in &self.data.group(self.draft.group).unwrap().cores {
                        if let Some(edit) = ui
                            .push_id(core.index, |ui| {
                                core_row(ui, core, self.draft.mask, allowed)
                            })
                            .inner
                        {
                            change = Some(edit);
                        }
                    }
                });
                if let Some((bits, on)) = change {
                    self.mask(bits, on);
                }
            });
        ui.horizontal_wrapped(|ui| {
            let can_apply = editable && !self.applied && self.data.is_change(self.draft);
            let effect = match self.data.target {
                Target::Process(_) => "Изменить разрешённые ЦП для всего процесса",
                Target::Thread(_) => "Изменить привязку только выбранного TID",
            };
            if tm_fluent::accent_button(ui, tr("Применить"), can_apply)
                .on_hover_text(effect)
                .clicked()
            {
                *choice =
                    Choice::Placement(Request::Apply(Box::new(self.data.clone()), self.draft));
            }
            if ui.button("Закрыть").clicked() {
                *choice = Choice::Close;
            }
            if let Some(reason) = self.data.read_only {
                ui.weak(reason);
            } else if self.applied {
                ui.label(tr("Подтверждено Windows"));
            } else if self.draft.mask == 0 {
                ui.weak(tr("Выберите хотя бы один ЦП"));
            } else {
                ui.weak(format!("Выбрано ЦП: {}", self.draft.mask.count_ones()));
            }
        });
    }
}
fn core_row(ui: &mut Ui, core: &Core, draft: usize, allowed: usize) -> Option<(usize, bool)> {
    let mut change = None;
    ui.horizontal_wrapped(|ui| {
        let possible = core.mask & allowed;
        if let Some(on) = toggle(ui, format!("Ядро {}", core.index), draft, possible) {
            change = Some((possible, on));
        }
        ui.separator();
        let mut rest = core.mask;
        while rest != 0 {
            let i = rest.trailing_zeros();
            let bit = 1usize << i;
            rest &= !bit;
            let mut on = draft & bit != 0;
            if ui
                .add_enabled(
                    allowed & bit != 0,
                    Checkbox::new(&mut on, format!("ЦП {i}")),
                )
                .on_disabled_hover_text("Этот ЦП недоступен для выбора.")
                .changed()
            {
                change = Some((bit, on));
            }
        }
    });
    change
}
fn toggle(
    ui: &mut Ui,
    label: impl Into<egui::WidgetText>,
    draft: usize,
    available: usize,
) -> Option<bool> {
    let some = draft & available;
    let mut all = available != 0 && some == available;
    let partial = some != 0 && some != available;
    let r = ui.add_enabled(
        available != 0,
        Checkbox::new(&mut all, label).indeterminate(partial),
    );
    if partial {
        ui.ctx()
            .accesskit_node_builder(r.id, |n| n.set_toggled(egui::accesskit::Toggled::Mixed));
    }
    r.changed().then_some(all)
}
