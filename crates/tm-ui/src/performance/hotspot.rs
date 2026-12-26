use eframe::egui::{self, Ui};
use std::{
    sync::mpsc::{Receiver, TryRecvError},
    time::{Duration, Instant},
};
use tm_windows::i18n::tr;
use tm_windows::performance::{Resource, hotspot::Report};

#[derive(Default)]
pub(super) struct Tool {
    key: String,
    requested: bool,
    pending: Option<(Receiver<Report>, Instant)>,
    result: Option<Report>,
    error: Option<&'static str>,
}
impl Tool {
    pub(super) fn show(&mut self, ui: &mut Ui, r: &Resource) {
        let busy = self.pending.is_some() || self.requested;
        ui.horizontal_wrapped(|ui| {
            let button = ui
                .add_enabled(!busy, egui::Button::new(tr("Проверить hotspot")))
                .on_hover_text("Запросить новый замер, даже если мониторинг на паузе.");
            if button.clicked() {
                self.key.clone_from(&r.key);
                self.result = None;
                self.error = None;
                self.requested = true;
            }
            if self.key == r.key && busy {
                ui.weak(tr("Опрос датчиков…"));
            }
        });
        if self.key != r.key {
            return;
        }
        if let Some(error) = self.error {
            ui.label(error);
        }
        if let Some(report) = &self.result {
            if let Some(card) = report.cards.iter().find(|c| c.matches(r)) {
                let text = format!(
                    "Разовая проверка · {}\n{}",
                    report.checked_local(),
                    card.text()
                );
                ui.label(&text);
                if card.die.is_some() {
                    ui.weak(format!(
                        "Службы: TM — {}; PawnIO — {}.",
                        report.tm_service.label(),
                        report.pawnio.label()
                    ));
                }
                if ui.small_button("Скопировать результат").clicked() {
                    ui.ctx().copy_text(text);
                }
            } else {
                ui.weak(tr("Выбранная видеокарта больше не присутствует в ответе."));
            }
        }
    }
    pub(super) fn poll(
        &mut self,
        ctx: &egui::Context,
        start: impl FnOnce() -> Option<Receiver<Report>>,
    ) {
        if std::mem::take(&mut self.requested) {
            if let Some(rx) = start() {
                self.pending = Some((rx, Instant::now() + Duration::from_secs(12)));
            } else {
                self.error = Some("Фоновый сборщик недоступен.");
            }
            ctx.request_repaint();
        }
        if let Some((rx, deadline)) = &self.pending {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                self.error = Some("Не получен новый ответ. Попробуйте проверить hotspot ещё раз.");
            } else {
                match rx.try_recv() {
                    Ok(report) => self.result = Some(report),
                    Err(TryRecvError::Disconnected) => {
                        self.error = Some("Связь со сборщиком прервалась.")
                    }
                    Err(TryRecvError::Empty) => {
                        ctx.request_repaint_after(remaining);
                        return;
                    }
                }
            }
            self.pending = None;
            ctx.request_repaint();
        }
    }
}
