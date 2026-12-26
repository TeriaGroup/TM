use std::{
    io,
    sync::mpsc::{self, Receiver, Sender},
    thread::{self, JoinHandle},
};
use tm_windows::i18n::{fmt_tr, tr};
use tm_windows::management::{services, sessions, startup};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Services,
    Users,
    Startup,
}

#[derive(Clone)]
pub enum Action {
    Service(String, services::Action),
    Startup(startup::Entry, bool),
    UndoToggle(startup::Entry, bool),
    Remove(startup::Entry),
    Restore(std::sync::Arc<startup::Removal>),
    Session(sessions::Session, bool),
    Console,
    StartupSettings,
}
impl Action {
    pub fn kind(&self) -> Kind {
        match self {
            Self::Service(..) | Self::Console => Kind::Services,
            Self::Startup(..)
            | Self::UndoToggle(..)
            | Self::Remove(..)
            | Self::Restore(..)
            | Self::StartupSettings => Kind::Startup,
            Self::Session(..) => Kind::Users,
        }
    }
    pub fn prompt(&self) -> String {
        match self {
            Self::Service(name, action) => fmt_tr(
                "{0} службу «{1}»?",
                &[
                    match action {
                        services::Action::Start => tr("Запустить"),
                        services::Action::Stop => tr("Остановить"),
                        services::Action::Restart => tr("Перезапустить"),
                    }
                    .to_string(),
                    name.to_string(),
                ],
            ),
            Self::Session(session, true) => fmt_tr(
                "Завершить сеанс {0} (ID {1})? Приложения пользователя закроются, несохранённые данные могут быть потеряны.",
                &[session.name.clone(), session.id.to_string()],
            ),
            Self::Session(session, false) => fmt_tr(
                "Отключить сеанс {0} (ID {1})? Приложения пользователя продолжат работать.",
                &[session.name.clone(), session.id.to_string()],
            ),
            Self::Startup(entry, enabled) | Self::UndoToggle(entry, enabled) => fmt_tr(
                "{0} «{1}» при входе в Windows?",
                &[
                    if *enabled {
                        tr("Запускать")
                    } else {
                        tr("Отключить запуск")
                    }
                    .to_string(),
                    entry.name.clone(),
                ],
            ),
            Self::Remove(e) => fmt_tr(
                "Убрать «{0}» из автозагрузки? Будет сохранена резервная копия записи. Само приложение останется на компьютере.",
                &[e.name.clone()],
            ),
            Self::Restore(r) => fmt_tr("Восстановить «{0}»?", &[r.entry.name.clone()]),
            Self::Console | Self::StartupSettings => String::new(),
        }
    }
    fn run(&self) -> io::Result<Option<Change>> {
        match self {
            Self::Startup(e, on) | Self::UndoToggle(e, on) => {
                startup::toggle(e, *on)?;
                let mut after = e.clone();
                after.enabled = Some(*on);
                after.disabled_at = None;
                let undo = matches!(self, Self::Startup(..))
                    .then(|| Self::UndoToggle(after.clone(), !*on));
                return Ok(Some(Change {
                    message: fmt_tr(
                        "«{0}»: запуск по этой записи при следующем входе {1}.",
                        &[
                            e.name.clone(),
                            if *on {
                                tr("включён")
                            } else {
                                tr("отключён")
                            }
                            .to_string(),
                        ],
                    ),
                    undo,
                    selection: Some(after),
                    backup: None,
                }));
            }
            Self::Remove(e) => {
                let r = startup::remove(e)?;
                let backup = r.backup.clone();
                return Ok(Some(Change {
                    message: fmt_tr(
                        "«{0}» убрано из автозагрузки. Копия сохранена.",
                        &[e.name.clone()],
                    ),
                    undo: Some(Self::Restore(r.into())),
                    selection: None,
                    backup: Some(backup),
                }));
            }
            Self::Restore(r) => {
                startup::restore(r)?;
                return Ok(Some(Change {
                    message: fmt_tr("Запись «{0}» восстановлена.", &[r.entry.name.clone()]),
                    selection: Some(r.entry.clone()),
                    undo: None,
                    backup: Some(r.backup.clone()),
                }));
            }
            Self::Service(name, action) => services::change(name, *action)?,
            Self::Session(session, sign_out) => sessions::disconnect(session, *sign_out)?,
            Self::Console => services::open_console()?,
            Self::StartupSettings => startup::open_settings()?,
        }
        Ok(None)
    }
}
pub struct Change {
    pub message: String,
    pub undo: Option<Action>,
    pub selection: Option<startup::Entry>,
    pub backup: Option<std::path::PathBuf>,
}
pub enum Job {
    NetworkHistory,
    Load(Kind),
    Description(String, eframe::egui::Context),
    Act(Action),
}
pub enum Reply {
    NetworkHistory(io::Result<tm_windows::management::network_history::Report>),
    Services(io::Result<Vec<services::Service>>),
    Users(io::Result<Vec<sessions::Session>>),
    Startup(startup::Inventory, Option<u32>),
    Description(String, io::Result<String>),
    Action(Kind, io::Result<Option<Change>>),
}
pub struct Worker {
    request: Option<Sender<Job>>,
    pub replies: Receiver<Reply>,
    thread: Option<JoinHandle<()>>,
}
impl Worker {
    #[cfg(test)]
    pub(super) fn with_reply(reply: Reply) -> Self {
        let (tx, replies) = mpsc::channel();
        tx.send(reply).unwrap();
        Self {
            request: None,
            replies,
            thread: None,
        }
    }
    pub fn new() -> io::Result<Self> {
        let (request, jobs) = mpsc::channel();
        let (answers, replies) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("management".into())
            .spawn(move || {
                for job in jobs {
                    let reply = match job {
                        Job::NetworkHistory => {
                            // Reading a month across all profiles can take seconds. Keep service
                            // and session operations available while this read-only query runs.
                            let output = answers.clone();
                            let query = thread::Builder::new()
                                .name("network-history".into())
                                .spawn(move || {
                                    let _ = output.send(Reply::NetworkHistory(
                                        tm_windows::management::network_history::last_30_days(),
                                    ));
                                });
                            match query {
                                Ok(_) => continue,
                                Err(e) => Reply::NetworkHistory(Err(e)),
                            }
                        }
                        Job::Load(Kind::Services) => Reply::Services(services::list()),
                        Job::Load(Kind::Users) => Reply::Users(sessions::list()),
                        Job::Load(Kind::Startup) => {
                            Reply::Startup(startup::inventory(), startup::last_bios_ms())
                        }
                        Job::Description(name, ctx) => {
                            let result = services::description(&name);
                            if answers.send(Reply::Description(name, result)).is_err() {
                                break;
                            }
                            // A paused Services page has no refresh deadline.
                            ctx.request_repaint();
                            continue;
                        }
                        Job::Act(action) => Reply::Action(action.kind(), action.run()),
                    };
                    if answers.send(reply).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self {
            request: Some(request),
            replies,
            thread: Some(thread),
        })
    }
    pub fn send(&self, job: Job) -> io::Result<()> {
        self.request
            .as_ref()
            .ok_or_else(|| io::Error::other("Сбор данных остановлен."))?
            .send(job)
            .map_err(|_| io::Error::other("Сбор данных остановлен."))
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.request.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Context, RawInput};
    use std::time::Duration;

    #[test]
    fn service_description_wakes_a_paused_ui_after_queuing_its_reply() {
        let ctx = Context::default();
        for _ in 0..3 {
            let _ = ctx.run(RawInput::default(), |_| {});
        }
        let (repaint, notice) = mpsc::channel();
        ctx.set_request_repaint_callback(move |_| {
            let _ = repaint.send(());
        });
        let worker = Worker::new().unwrap();
        // Both a description and a failed lookup must be delivered while paused.
        let name = format!("TM-test-unregistered-service-{}", std::process::id());
        worker.send(Job::Description(name.clone(), ctx)).unwrap();
        notice
            .recv_timeout(Duration::from_secs(5))
            .expect("missing redraw after service lookup");
        assert!(
            matches!(worker.replies.try_recv(),Ok(Reply::Description(returned,_)) if returned==name)
        );
    }
}
