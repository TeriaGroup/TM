use super::{Choice, Reply};
use eframe::egui::{self, Ui};
use std::io;
use tm_core::ProcessKey;
use tm_windows::details::gpu_preference::{self as gpu, Preference, Profile};
#[cfg(test)]
mod tests;

pub(super) enum Request {
    Load(ProcessKey),
    Apply(Box<Profile>, Preference),
}
impl Request {
    pub(super) fn run(self) -> io::Result<Reply> {
        let (profile, saved) = match self {
            Self::Load(k) => (gpu::inspect(k)?, false),
            Self::Apply(before, next) => (gpu::apply(&before, next)?, true),
        };
        Ok(Reply::Gpu(Box::new(profile), saved))
    }
}
pub(super) struct View {
    data: Profile,
    draft: Preference,
    saved: bool,
    error: Option<String>,
}
impl View {
    pub(super) fn new(data: Profile, saved: bool) -> Self {
        Self {
            draft: data.current.clone(),
            data,
            saved,
            error: None,
        }
    }
    pub(super) fn failed(&mut self, e: io::Error) {
        self.saved = false;
        self.error = Some(e.to_string());
    }
    fn current(&self) -> String {
        match &self.data.current {
            Preference::System => "Выбор Windows".into(),
            Preference::PowerSaving => "Энергосбережение".into(),
            Preference::HighPerformance => "Высокая производительность".into(),
            Preference::Specific(id) => match self.data.unique_card(*id) {
                Some(c) => format!("GPU {} · {}", c.index, c.name),
                None => format!("{id} (карта отсутствует или неразличима)"),
            },
            Preference::Other(_) => "Другое правило Windows".into(),
        }
    }
    pub(super) fn show(&mut self, ui: &mut Ui) -> Choice {
        ui.heading("Предпочитаемый GPU");
        ui.add(
            egui::Label::new(&self.data.application)
                .wrap()
                .selectable(true),
        );
        ui.label(format!("Сейчас в настройках: {}", self.current()));
        ui.separator();
        let mut changed = ui
            .radio_value(&mut self.draft, Preference::System, "Выбор Windows")
            .changed();
        if !self.data.specific_supported {
            ui.weak("Для выбора конкретной видеокарты нужна Windows 11.");
        } else if self.data.cards.len() < 2 {
            ui.weak("Для назначения нужны две доступные аппаратные видеокарты.");
        } else {
            for c in &self.data.cards {
                let unique = self.data.unique_card(c.id).is_some();
                let pref = Preference::Specific(c.id);
                let label = format!("GPU {} · {}", c.index, c.name);
                let response = ui
                    .add_enabled(
                        unique,
                        egui::RadioButton::new(unique && self.draft == pref, label),
                    )
                    .on_hover_text(format!("Идентификатор Windows: {}", c.id))
                    .on_disabled_hover_text("У нескольких карт одинаковый идентификатор Windows.");
                if response.clicked() {
                    self.draft = pref;
                    changed = true;
                }
            }
            if self
                .data
                .cards
                .iter()
                .any(|c| self.data.unique_card(c.id).is_none())
            {
                ui.weak("Карты с одинаковыми VEN, DEV и SUBSYS нельзя назначить по отдельности.");
            }
        }
        if changed {
            self.saved = false;
        }
        ui.separator();
        if self.saved {
            ui.label("Предпочтение сохранено. Полностью перезапустите приложение.");
        } else {
            ui.label(
                "Выбор действует для следующих запусков этого приложения у текущего пользователя.",
            );
        }
        ui.weak("Приложение может выбрать GPU самостоятельно. Фактическую карту показывает столбец «Движок GPU».");
        if let Some(e) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
        let mut choice = Choice::Keep;
        ui.horizontal_wrapped(|ui| {
            let valid = match self.draft {
                Preference::System => true,
                Preference::Specific(id) => self.data.can_select(id),
                _ => false,
            };
            if ui
                .add_enabled(
                    valid && self.draft != self.data.current && self.error.is_none(),
                    egui::Button::new("Применить"),
                )
                .clicked()
            {
                choice = Choice::Gpu(Request::Apply(
                    Box::new(self.data.clone()),
                    self.draft.clone(),
                ));
            }
            if ui.button("Обновить").clicked() {
                choice = Choice::Gpu(Request::Load(self.data.process));
            }
            if ui.button("Закрыть").clicked() {
                choice = Choice::Close;
            }
        });
        choice
    }
}
