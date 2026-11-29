mod credentials;
mod github;
mod package;

use crate::settings::Settings;
use eframe::egui::{self, Context, Ui};
use github::{Github, Latest};
use package::Pending;
use std::{
    path::PathBuf,
    sync::mpsc::{self, Receiver, TryRecvError},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

enum Found {
    Current,
    Empty,
    Portable(semver::Version),
    Ready(Pending),
}
enum Event {
    Downloading(semver::Version),
    Finished(Result<Found, String>),
}
const DAY: u64 = 24 * 60 * 60;

pub(crate) struct Updates {
    installed: Option<PathBuf>,
    worker: Option<Receiver<Event>>,
    status: String,
    ready: Option<Pending>,
    token: String,
    token_status: String,
    launched: bool,
    skip_exit: bool,
}
impl Default for Updates {
    fn default() -> Self {
        Self {
            installed: tm_windows::installation::installed_gui().ok().flatten(),
            worker: None,
            status: "Проверка ещё не выполнялась в этом сеансе.".into(),
            ready: None,
            token: String::new(),
            token_status: String::new(),
            launched: false,
            skip_exit: false,
        }
    }
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
impl Updates {
    pub fn skip_exit_update(&mut self) {
        self.skip_exit = true;
    }
    fn check(&mut self, ctx: &Context) {
        if self.worker.is_some() || self.launched {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        let installed = self.installed.clone();
        let spawn = std::thread::Builder::new()
            .name("github-releases".into())
            .spawn(move || {
                let result = (|| {
                    let dir = installed
                        .as_deref()
                        .map(package::cache)
                        .transpose()
                        .map_err(|e| e.to_string())?;
                    if let Some(dir) = &dir {
                        package::cleanup(dir);
                    }
                    let api = Github::new()?;
                    match api.latest()? {
                        Latest::Current => Ok(Found::Current),
                        Latest::NoRelease => Ok(Found::Empty),
                        Latest::New(release) => match dir {
                            None => Ok(Found::Portable(release.version)),
                            Some(dir) => {
                                let _ = tx.send(Event::Downloading(release.version.clone()));
                                ctx.request_repaint();
                                Pending::download(&api, release, &dir).map(Found::Ready)
                            }
                        },
                    }
                })();
                let _ = tx.send(Event::Finished(result));
                ctx.request_repaint();
            });
        match spawn {
            Ok(_) => {
                self.worker = Some(rx);
                self.status = "Проверяем GitHub Releases…".into();
            }
            Err(e) => self.status = format!("Не удалось начать проверку: {e}"),
        }
    }
    pub fn poll(&mut self, ctx: &Context, settings: &mut Settings) -> Option<String> {
        let time = now();
        if self.installed.is_some()
            && settings.auto_update
            && self.worker.is_none()
            && self.ready.is_none()
            && !self.launched
        {
            let remaining = settings.next_update_check.saturating_sub(time);
            if remaining == 0 || remaining > DAY {
                settings.next_update_check = time + 3600;
                self.check(ctx);
            } else {
                ctx.request_repaint_after(Duration::from_secs(remaining));
            }
        }
        let event = match self.worker.as_ref()?.try_recv() {
            Ok(event) => event,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => {
                Event::Finished(Err("Проверка прервана. Повторите попытку.".into()))
            }
        };
        match event {
            Event::Downloading(v) => {
                self.status = format!("Скачиваем TM {v} и проверяем SHA-256…");
                ctx.request_repaint();
            }
            Event::Finished(result) => {
                self.worker = None;
                settings.next_update_check = time + if result.is_ok() { DAY } else { 3600 };
                self.status = match result {
                    Err(e) => e,
                    Ok(Found::Current) => "Установлена актуальная версия.".into(),
                    Ok(Found::Empty) => "В репозитории пока нет стабильных релизов.".into(),
                    Ok(Found::Portable(v)) => format!(
                        "Доступна версия {v}. Для переносной копии скачайте установщик со страницы релизов."
                    ),
                    Ok(Found::Ready(pending)) => {
                        let msg = format!("TM {} скачан и проверен.", pending.version);
                        self.ready = Some(pending);
                        self.status = msg.clone();
                        return Some(if settings.auto_update {
                            format!("{msg} Обновление установится при закрытии TM.")
                        } else {
                            format!("{msg} Установка доступна в параметрах.")
                        });
                    }
                };
                ctx.request_repaint();
            }
        }
        None
    }
    fn apply(&mut self) -> bool {
        if self.launched {
            return false;
        }
        let Some(ready) = self.ready.as_mut() else {
            return false;
        };
        match ready.launch() {
            Ok(()) => {
                self.launched = true;
                true
            }
            Err(e) => {
                self.status = format!(
                    "Установщик не запущен: {e}. Можно повторить или закрыть TM без обновления."
                );
                self.skip_exit = true;
                false
            }
        }
    }
    pub fn on_close(&mut self, ctx: &Context, auto: bool) {
        if auto
            && !self.launched
            && !self.skip_exit
            && self.ready.is_some()
            && ctx.input(|i| i.viewport().close_requested())
            && !self.apply()
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
    }
    pub fn controls(&mut self, ui: &mut Ui, settings: &mut Settings) {
        ui.label(format!("Текущая версия: {}", github::VERSION));
        if github::bundled_token().is_some() {
            ui.label("Доступ к обновлениям встроен. Личный токен GitHub не требуется.");
        }
        if self.installed.is_some() {
            tm_fluent::switch_row(
                ui,
                "Автообновление при выходе",
                "Проверять GitHub раз в сутки. Если новая версия готова, установить её при закрытии TM без перезагрузки Windows.",
                &mut settings.auto_update,
            );
        } else {
            ui.label("Переносная копия: автоматическая установка доступна в установленном TM.");
        }
        ui.label(&self.status);
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    self.worker.is_none() && self.ready.is_none(),
                    egui::Button::new("Проверить сейчас"),
                )
                .clicked()
            {
                self.check(ui.ctx());
            }
            if self.ready.is_some()
                && ui.button("Установить и закрыть TM").clicked()
                && self.apply()
            {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            }
            ui.hyperlink_to("Релизы GitHub", "https://github.com/TeriaGroup/TM/releases");
        });
        ui.collapsing("Доступ к обновлениям GitHub", |ui| {
            self.access_controls(ui)
        });
    }
    fn access_controls(&mut self, ui: &mut Ui) {
        if github::bundled_token().is_some() {
            ui.label("При необходимости можно указать свой токен для TeriaGroup/TM с правом Contents: read. Если удалить его, TM продолжит использовать встроенный доступ.");
        } else {
            ui.label("В этой сборке нет встроенного доступа. Для приватного TeriaGroup/TM нужен токен с правом Contents: read.");
        }
        ui.label("Личный токен хранится в диспетчере учётных данных Windows.");
        ui.hyperlink_to("Создать токен на GitHub", "https://github.com/settings/personal-access-tokens/new?name=TM%20Updates&target_name=TeriaGroup&contents=read");
        let label = ui.label("Токен GitHub");
        ui.add(
            egui::TextEdit::singleline(&mut self.token)
                .password(true)
                .char_limit(2560),
        )
        .labelled_by(label.id);
        ui.add_enabled_ui(self.worker.is_none(), |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(
                        !self.token.trim().is_empty(),
                        egui::Button::new("Сохранить токен"),
                    )
                    .clicked()
                {
                    match credentials::save(&self.token) {
                        Ok(()) => {
                            self.token.clear();
                            self.token_status = "Токен сохранён.".into();
                            if self.ready.is_none() {
                                self.check(ui.ctx());
                            }
                        }
                        Err(e) => self.token_status = format!("Не удалось сохранить токен: {e}"),
                    }
                }
                if ui.button("Удалить токен").clicked() {
                    self.token_status = match credentials::forget() {
                        Ok(()) => {
                            self.token.clear();
                            if self.ready.is_none() {
                                self.check(ui.ctx());
                            }
                            "Личный токен удалён.".into()
                        }
                        Err(e) => format!("Не удалось удалить токен: {e}"),
                    };
                }
            });
        });
        if !self.token_status.is_empty() {
            ui.label(&self.token_status);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn manual_and_automatic_checks_share_a_worker_and_back_off_after_error() {
        let ctx = Context::default();
        let mut settings: Settings = serde_json::from_str("{}").unwrap();
        assert!(settings.auto_update);
        let (sender, receiver) = mpsc::channel();
        let mut updates = Updates {
            worker: Some(receiver),
            ..Default::default()
        };
        updates.check(&ctx);
        sender
            .send(Event::Finished(Err("offline".into())))
            .ok()
            .unwrap();
        updates.poll(&ctx, &mut settings);
        assert_eq!(updates.status, "offline");
        assert!(updates.worker.is_none() && updates.ready.is_none());
        assert!(settings.next_update_check > now());
        updates.installed = Some("fixture".into());
        updates.poll(&ctx, &mut settings);
        assert!(updates.worker.is_none());
        settings.auto_update = false;
        settings.next_update_check = 0;
        updates.poll(&ctx, &mut settings);
        assert!(updates.worker.is_none());
    }
}
