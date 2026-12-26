use tm_windows::i18n::{fmt_tr, tr};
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
            Err(e) => self.status = fmt_tr("Не удалось начать проверку: {0}", &[e.to_string()]),
        }
    }
    pub fn poll(&mut self, ctx: &Context, settings: &mut Settings) -> Option<semver::Version> {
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
                self.status = fmt_tr("Скачиваем TM {0} и проверяем SHA-256…", &[v.to_string()]);
                ctx.request_repaint();
            }
            Event::Finished(result) => {
                self.worker = None;
                settings.next_update_check = time + if result.is_ok() { DAY } else { 3600 };
                self.status = match result {
                    Err(e) => e,
                    Ok(Found::Current) => "Установлена актуальная версия.".into(),
                    Ok(Found::Empty) => "В репозитории пока нет стабильных релизов.".into(),
                    Ok(Found::Portable(v)) => fmt_tr(
                        "Доступна версия {0}. Для переносной копии скачайте установщик со страницы релизов.",
                        &[v.to_string()],
                    ),
                    Ok(Found::Ready(pending)) => {
                        let version = pending.version.clone();
                        self.status = fmt_tr("TM {0} скачан и проверен.", &[version.to_string()]);
                        self.ready = Some(pending);
                        return Some(version);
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
                self.status = fmt_tr(
                    "Установщик не запущен: {0}. Можно повторить или закрыть TM без обновления.",
                    &[e.to_string()],
                );
                self.skip_exit = true;
                false
            }
        }
    }
    pub fn installs_on_close(&self, auto: bool) -> bool {
        auto && !self.launched && !self.skip_exit && self.ready.is_some()
    }
    pub fn on_close(&mut self, ctx: &Context, auto: bool) {
        if self.installs_on_close(auto)
            && ctx.input(|i| i.viewport().close_requested())
            && !self.apply()
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
    }
    pub fn controls(&mut self, ui: &mut Ui, settings: &mut Settings) {
        ui.label(fmt_tr(
            "Текущая версия: {0}",
            &[github::VERSION.to_string()],
        ));
        if self.installed.is_some() {
            tm_fluent::switch_row(
                ui,
                tr("Автообновление при выходе"),
                tr(
                    "Проверять GitHub раз в сутки. Если новая версия готова, установить её при закрытии TM без перезагрузки Windows.",
                ),
                &mut settings.auto_update,
            );
        } else {
            ui.label(tr(
                "Переносная копия: автоматическая установка доступна в установленном TM.",
            ));
        }
        ui.label(&self.status);
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    self.worker.is_none() && self.ready.is_none(),
                    egui::Button::new(tr("Проверить сейчас")),
                )
                .clicked()
            {
                self.check(ui.ctx());
            }
            if self.ready.is_some()
                && ui.button(tr("Установить и закрыть TM")).clicked()
                && self.apply()
            {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            }
            ui.hyperlink_to("Релизы GitHub", "https://github.com/TeriaGroup/TM/releases");
        });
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
