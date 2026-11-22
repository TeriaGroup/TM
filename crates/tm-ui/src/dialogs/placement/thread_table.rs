use super::{describe, list_height};
use eframe::egui::{self, Ui};
use tm_core::ProcessKey;
use tm_windows::details::affinity::{ThreadKey, ThreadRow};

pub(super) struct ThreadTable {
    rows: Vec<ThreadRow>,
    visible: Vec<usize>,
}
impl ThreadTable {
    pub(super) fn new(rows: Vec<ThreadRow>, filter: &str) -> Self {
        let mut table = Self {
            rows,
            visible: Vec::new(),
        };
        table.filter(filter);
        table
    }
    fn filter(&mut self, text: &str) {
        let q = text.trim().to_lowercase();
        self.visible.clear();
        self.visible
            .extend(self.rows.iter().enumerate().filter_map(|(i, r)| {
                (q.is_empty()
                    || r.tid.to_string().contains(&q)
                    || r.name.to_lowercase().contains(&q))
                .then_some(i)
            }));
    }
    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        owner: ProcessKey,
        filter: &mut String,
        start: f32,
        height: f32,
    ) -> Option<ThreadKey> {
        let id = ui.make_persistent_id(("thread-filter", owner));
        if tm_fluent::search_field(
            ui,
            id,
            filter,
            "Поиск потоков по TID или имени",
            |ui, edit| {
                ui.add(
                    edit.hint_text("Поиск по TID или имени")
                        .desired_width(f32::INFINITY),
                )
            },
        )
        .changed()
        {
            self.filter(filter);
        }
        ui.weak(format!(
            "Потоков: {} из {} · по убыванию времени ЦП",
            self.visible.len(),
            self.rows.len()
        ));
        if self.visible.is_empty() {
            ui.label(if self.rows.is_empty() {
                "Нет доступных потоков."
            } else {
                "Совпадений нет."
            });
            return None;
        }
        let room = list_height(ui, start, height);
        let row_h = ui.spacing().interact_size.y;
        let mut picked = None;
        egui::ScrollArea::vertical()
            .id_salt(("threads", owner))
            .min_scrolled_height(room.min(row_h))
            .max_height(room)
            .auto_shrink([false, true])
            .show_rows(ui, row_h, self.visible.len(), |ui, range| {
                for &i in &self.visible[range] {
                    let row = &self.rows[i];
                    let id = row.key.map_or((row.tid, 0), |k| (k.tid, k.created_at));
                    if ui.push_id(id, |ui| thread_button(ui, row, row_h)).inner {
                        picked = row.key;
                    }
                }
            });
        picked
    }
}
fn thread_button(ui: &mut Ui, r: &ThreadRow, height: f32) -> bool {
    let cpu = r.cpu_ticks.map_or_else(
        || "—".into(),
        |ticks| {
            let ms = ticks / 10_000;
            format!("{},{:03} с", ms / 1000, ms % 1000)
        },
    );
    let name = if r.key.is_none() {
        "данные недоступны"
    } else if r.name.is_empty() {
        "без имени"
    } else {
        &r.name
    };
    let placement = r
        .current
        .map_or_else(|| "привязка неизвестна".into(), describe);
    let label = format!("TID {} · {name} · {cpu} · {placement}", r.tid);
    let tooltip=r.unavailable.clone().unwrap_or_else(|| {
        format!("TID {} · {name}\nВремя ЦП: {cpu}\nПривязка в основной группе: {placement}\nОткрыть привязку потока",r.tid)
    });
    ui.add_enabled(
        r.key.is_some(),
        egui::Button::new(label)
            .truncate()
            .min_size(egui::vec2(ui.available_width(), height)),
    )
    .on_hover_text(&tooltip)
    .on_disabled_hover_text(&tooltip)
    .clicked()
}
