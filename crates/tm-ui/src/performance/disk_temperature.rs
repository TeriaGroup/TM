use super::help::Help;
use eframe::egui::{self, Ui};
use std::borrow::Cow;
use tm_windows::i18n::tr;
use tm_windows::performance::{Resource, Snapshot, diagnostics::DiskTemperatures};

fn label(index: u16) -> Cow<'static, str> {
    if index == 0 {
        "Общая температура".into()
    } else {
        format!("Датчик температуры {index}").into()
    }
}

pub(super) fn overall(temps: &DiskTemperatures) -> Option<String> {
    temps.get(&0).map(|t| format!("{} °C", t.celsius))
}

pub(super) fn report(temps: &DiskTemperatures) -> impl Iterator<Item = String> + '_ {
    temps
        .iter()
        .map(|(&index, t)| format!("{}\t{} °C\t{}", label(index), t.celsius, t.source))
}

pub(super) fn show(ui: &mut Ui, disk: &Resource, help: &mut Help, snapshot: &Snapshot) {
    let temps = &disk.diagnostics.disk_temperatures;
    let Some(first) = temps.values().next() else {
        ui.weak(tr("Нет показаний температуры накопителя."));
        return;
    };
    ui.strong(tr("Температуры накопителя"));
    let same_source = temps.values().all(|t| t.source == first.source);
    egui::Grid::new(("disk-temperatures", &disk.key))
        .num_columns(2)
        .striped(true)
        .max_col_width((ui.available_width() * 0.48).max(48.))
        .show(ui, |ui| {
            for (&index, t) in temps {
                let label = label(index);
                let value = format!("{} °C", t.celsius);
                let name = ui.label(label.as_ref());
                let cell = if same_source {
                    ui.monospace(&value)
                } else {
                    ui.vertical(|ui| {
                        ui.monospace(&value);
                        ui.weak(t.source);
                    })
                    .response
                };
                help.attach(
                    ui,
                    name.rect.union(cell.rect),
                    (&disk.key, "disk-temp", index),
                    disk.kind,
                    &label,
                    &value,
                    snapshot,
                );
                ui.end_row();
            }
        });
    if same_source {
        ui.weak(format!("Источник: {}", first.source));
    }
}
