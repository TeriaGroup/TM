mod controls;
#[cfg(test)]
mod regression;
mod store;
use super::table::{Cell, Row, Sort, bytes, draw, draw_sorted, duration, matches, sort_rows};
use eframe::egui;

use store::{Preview, Recorder, format_stamp};

use tm_windows::details::Record;

#[derive(Default)]
pub struct History {
    archive: Recorder,
    preview: Option<Preview>,
    requested: Option<std::time::Instant>,
    sort: Sort,
    reset: bool,
    show_system: bool,
    loading_network: bool,
    network_refresh: bool,
    network_report: Option<std::io::Result<tm_windows::management::network_history::Report>>,
    network_sort: Sort,
    network_rows: Vec<Row<String>>,
    network_selection: Option<String>,
    app_selection: Option<String>,
    network_filter: Option<(String, Sort)>,
}

impl History {
    pub fn refresh(&mut self) {
        self.requested = None;
        if self.show_system && !self.loading_network {
            self.network_filter = None;
            self.network_refresh = true;
        }
    }
    pub fn feed(&self) -> impl FnMut(&[Record]) + Send + 'static + use<> {
        self.archive.feed()
    }
    pub fn network_result(
        &mut self,
        result: std::io::Result<tm_windows::management::network_history::Report>,
    ) {
        self.loading_network = false;
        self.network_filter = None;
        self.network_report = Some(result);
    }

    pub fn show(&mut self, ui: &mut egui::Ui, query: &str) -> bool {
        ui.add_space(4.0);
        controls::sources(ui, &mut self.show_system);
        ui.add_space(8.0);
        if self.show_system {
            let requested = std::mem::take(&mut self.network_refresh);
            let mut reload = (self.network_report.is_none() || requested) && !self.loading_network;
            let range = self
                .network_report
                .as_ref()
                .and_then(|r| r.as_ref().ok())
                .map(|r| format!("Последние 30 дней · профилей: {}", r.profiles))
                .unwrap_or_else(|| "Последние 30 дней".into());
            reload |= controls::range_action(
                ui,
                &range,
                "За этот период Windows учитывает отправленные и полученные байты по профилям подключения.",
                "Обновить",
                !self.loading_network,
                self.loading_network,
            );
            ui.add_space(6.0);
            if let Some(result) = &self.network_report {
                match result {
                    Ok(report) => {
                        if !report.warnings.is_empty() {
                            ui.collapsing("Недоступные профили", |ui| {
                                for error in &report.warnings {
                                    ui.label(error);
                                }
                            });
                        }
                        if report.rows.is_empty() {
                            ui.label("Windows не вернула статистику приложений за этот период.");
                        }
                        if !self
                            .network_filter
                            .as_ref()
                            .is_some_and(|(q, s)| q == query && *s == self.network_sort)
                        {
                            self.network_rows = report
                                .rows
                                .iter()
                                .filter(|r| matches(query, &[&r.name, &r.id]))
                                .map(|r| Row {
                                    key: r.id.clone(),
                                    cells: vec![
                                        Cell::text(&r.name),
                                        Cell::metric(Some(r.received as f64), bytes),
                                        Cell::metric(Some(r.sent as f64), bytes),
                                        Cell::text(&r.id),
                                    ],
                                })
                                .collect();
                            sort_rows(&mut self.network_rows, self.network_sort);
                            self.network_filter = Some((query.to_string(), self.network_sort));
                        }
                        if self.network_rows.is_empty() && !report.rows.is_empty() {
                            ui.weak("Нет совпадений в сетевой статистике.");
                        }
                        if let Some(key) = draw_sorted(
                            ui,
                            "system-net-usage",
                            &[
                                ("Приложение", 200.),
                                ("Получено", 115.),
                                ("Отправлено", 115.),
                                ("Идентификатор", 165.),
                            ],
                            &self.network_rows,
                            &mut self.network_sort,
                            self.network_selection.as_ref(),
                            ui.available_height() - 8.,
                        ) {
                            self.network_selection = Some(key);
                        }
                    }
                    Err(e) => {
                        ui.colored_label(
                            ui.visuals().error_fg_color,
                            format!("Системная статистика недоступна: {e}"),
                        );
                    }
                }
            }
            self.loading_network |= reload;
            if self.loading_network {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(100));
            }
            return reload;
        }
        if let Some(preview) = self.archive.view() {
            self.preview = Some(preview);
        }
        if self
            .requested
            .is_none_or(|t| t.elapsed() >= std::time::Duration::from_secs(1))
        {
            self.archive.refresh();
            self.requested = Some(std::time::Instant::now());
        }
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(
                if self.preview.is_none() { 100 } else { 1000 },
            ));
        if let Some(message) = self.preview.as_ref().and_then(|v| v.notice.as_ref()) {
            ui.colored_label(ui.visuals().warn_fg_color, message);
        }
        let range = self
            .preview
            .as_ref()
            .map(|v| format!("С {}", format_stamp(v.start)))
            .unwrap_or_else(|| "Загрузка журнала…".into());
        if controls::range_action(
            ui,
            &range,
            "Сохранены измерения за время работы диспетчера. Срок хранения — 30 дней.",
            "Очистить журнал",
            self.preview.is_some(),
            self.preview.is_none(),
        ) {
            self.reset = true;
        }
        ui.add_space(6.0);
        if self.reset {
            let modal =
                egui::Modal::new(egui::Id::new("reset_usage_history")).show(ui.ctx(), |ui| {
                    ui.set_max_width((ui.ctx().screen_rect().width() - 40.).clamp(1., 420.));
                    ui.heading("Очистить журнал приложений?");
                    ui.label("Сохранённые диспетчером показатели ЦП, диска и сети будут удалены.");
                    ui.horizontal(|ui| {
                        if ui.button("Отмена").clicked() {
                            self.reset = false;
                        }
                        if ui.button("Очистить").clicked() {
                            self.archive.reset();
                            self.requested = None;
                            self.preview = None;
                            self.app_selection = None;
                            self.reset = false;
                        }
                    });
                });
            if modal.should_close() {
                self.reset = false;
            }
        }
        let rows: Vec<_> = self
            .preview
            .iter()
            .flat_map(|view| view.rows.iter())
            .filter(|v| matches(query, &[&v.name, &v.path]))
            .map(|v| Row {
                key: v.path.clone(),
                cells: vec![
                    Cell::text(&v.name),
                    Cell::metric(v.cpu.map(|v| v as f64 / 10_000_000.0), duration),
                    Cell::metric(v.network.map(|v| v as f64), bytes),
                    Cell::metric(v.disk.map(|v| v as f64), bytes),
                    Cell::text(&v.path),
                ],
            })
            .collect();
        if rows.is_empty() && self.preview.is_some() {
            ui.weak(if query.trim().is_empty() {
                "В журнале пока нет измерений."
            } else {
                "В журнале нет совпадений."
            });
        }
        if let Some(key) = draw(
            ui,
            "app-usage",
            &[
                ("Приложение", 200.),
                ("Время ЦП", 110.),
                ("Сеть", 110.),
                ("Диск", 110.),
                ("Путь", 165.),
            ],
            rows,
            &mut self.sort,
            self.app_selection.as_ref(),
            ui.available_height() - 10.,
        ) {
            self.app_selection = Some(key);
        }
        false
    }
}
