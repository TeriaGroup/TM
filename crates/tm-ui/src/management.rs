mod history;
mod jobs;
mod pages;
mod startup_page;
mod table;

use crate::shell::Page;
use eframe::egui;
use history::History;
use jobs::{Action, Job, Kind, Reply, Worker};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
use table::Sort;
pub(crate) use table::bytes as format_bytes;
#[cfg(test)]
mod regression;
use tm_windows::{
    details::Record,
    management::{services, sessions, startup},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Refresh {
    Background,
    Foreground,
}

pub struct Management {
    jobs: Option<Worker>,
    last: HashMap<Kind, Instant>,
    loading: HashMap<Kind, Refresh>,
    busy: Option<Kind>,
    service_rows: Vec<services::Service>,
    user_rows: Vec<sessions::Session>,
    startup_rows: Vec<startup::Entry>,
    bios_ms: Option<u32>,
    service: Option<String>,
    user: Option<u32>,
    user_process: Option<tm_core::ProcessKey>,
    go_to_process: Option<tm_core::ProcessKey>,
    cadence: Option<Duration>,
    startup: Option<startup::Entry>,
    startup_filter: startup_page::Filters,
    startup_notice: Option<jobs::Change>,
    startup_issues: Vec<String>,
    chosen_pid: Option<tm_core::ProcessKey>,
    end_process: Option<tm_core::ProcessKey>,
    clear_search: bool,
    pub file_command: Option<crate::dialogs::FileCommand>,
    description: Option<(String, Result<String, String>)>,
    filter_pid: Option<tm_core::ProcessKey>,
    sort_services: Sort,
    sort_users: Sort,
    sort_startup: Sort,
    sort_processes: Sort,
    history: History,
    confirm: Option<Action>,
    error: Option<String>,
    load_errors: HashMap<Kind, String>,
}

impl Default for Management {
    fn default() -> Self {
        let worker = Worker::new();
        let error = worker.as_ref().err().map(|e| e.to_string());
        Self {
            jobs: worker.ok(),
            error,
            load_errors: Default::default(),
            last: HashMap::new(),
            loading: HashMap::new(),
            busy: None,
            service_rows: Vec::new(),
            user_rows: Vec::new(),
            startup_rows: Vec::new(),
            bios_ms: None,
            service: None,
            user: None,
            user_process: None,
            go_to_process: None,
            cadence: Some(Duration::from_secs(5)),
            startup: None,
            startup_filter: Default::default(),
            startup_notice: None,
            startup_issues: vec![],
            chosen_pid: None,
            end_process: None,
            clear_search: false,
            file_command: None,
            description: None,
            filter_pid: None,
            sort_services: Sort::default(),
            sort_users: Sort::default(),
            sort_startup: Sort::default(),
            sort_processes: Sort::default(),
            history: History::default(),
            confirm: None,
        }
    }
}

impl Management {
    #[cfg(test)]
    pub(crate) fn offline_fixture() -> Self {
        let mut m = Self::default();
        m.set_cadence(None);
        for k in [Kind::Services, Kind::Users, Kind::Startup] {
            m.last.insert(k, Instant::now());
        }
        m.service_rows.push(services::Service {
            name: "TestSvc".into(),
            display: "Тестовая служба".into(),
            pid: 90,
            state: 4,
            accepts_stop: false,
        });
        m.user_rows.push(sessions::Session {
            id: 1,
            name: "User".into(),
            station: "Console".into(),
            state: 0,
            logon_time: Some(20),
        });
        m
    }
    pub fn take_process(&mut self) -> Option<tm_core::ProcessKey> {
        self.go_to_process.take()
    }
    pub fn take_end(&mut self) -> Option<tm_core::ProcessKey> {
        self.end_process.take()
    }
    pub fn take_clear_search(&mut self) -> bool {
        std::mem::take(&mut self.clear_search)
    }
    pub fn set_cadence(&mut self, cadence: Option<Duration>) {
        self.cadence = cadence;
    }
    pub fn refresh_current(&mut self, page: Page) {
        match page {
            Page::Services => self.load(Kind::Services, true),
            Page::Users => self.load(Kind::Users, true),
            Page::Startup => self.load(Kind::Startup, true),
            Page::History => self.history.refresh(),
            _ => {}
        }
    }
    pub fn history_feed(&self) -> impl FnMut(&[Record]) + Send + 'static + use<> {
        self.history.feed()
    }
    pub fn focus_services(&mut self, key: tm_core::ProcessKey) {
        self.filter_pid = (key.pid != 0 && key.created_at.is_some()).then_some(key);
        self.service = None;
        self.description = None;
        self.last.remove(&Kind::Services);
    }

    fn schedule(&mut self, job: Job) -> bool {
        let Some(worker) = &self.jobs else {
            return false;
        };
        if let Err(err) = worker.send(job) {
            self.error = Some(err.to_string());
            return false;
        }
        true
    }

    fn load(&mut self, kind: Kind, force: bool) {
        if let Some(refresh) = self.loading.get_mut(&kind) {
            if force {
                *refresh = Refresh::Foreground;
            }
            return;
        }
        if !force
            && self.last.get(&kind).is_some_and(|t| {
                self.cadence.is_none_or(|interval| {
                    t.elapsed()
                        < if kind == Kind::Startup {
                            interval.max(Duration::from_secs(10))
                        } else {
                            interval
                        }
                })
            })
        {
            return;
        }
        if self.schedule(Job::Load(kind)) {
            let refresh = if force || !self.last.contains_key(&kind) {
                Refresh::Foreground
            } else {
                Refresh::Background
            };
            self.loading.insert(kind, refresh);
        }
    }
    fn foreground_load(&self, kind: Kind) -> bool {
        self.loading.get(&kind) == Some(&Refresh::Foreground)
    }
    fn drain(&mut self) {
        let replies: Vec<_> = self
            .jobs
            .iter()
            .flat_map(|w| w.replies.try_iter())
            .collect();
        for reply in replies {
            let (kind, result) = match reply {
                Reply::NetworkHistory(result) => {
                    self.history.network_result(result);
                    continue;
                }
                Reply::Services(v) => (
                    Kind::Services,
                    v.map(|items| {
                        if self
                            .service
                            .as_ref()
                            .is_some_and(|name| !items.iter().any(|s| &s.name == name))
                        {
                            self.service = None;
                            self.description = None;
                        }
                        self.service_rows = items;
                    }),
                ),
                Reply::Users(v) => (Kind::Users, v.map(|items| self.replace_sessions(items))),
                Reply::Startup(v, bios) => {
                    self.bios_ms = bios;
                    self.startup = self
                        .startup
                        .as_ref()
                        .and_then(|old| v.entries.iter().find(|e| e.same_key(old)))
                        .cloned();
                    self.startup_rows = v.entries;
                    self.startup_issues = v.issues;
                    (Kind::Startup, Ok(()))
                }
                Reply::Description(name, result) => {
                    if self.service.as_ref() == Some(&name) {
                        self.description = Some((name, result.map_err(|e| e.to_string())));
                    }
                    continue;
                }
                Reply::Action(kind, result) => {
                    self.busy = None;
                    match result {
                        Ok(Some(change)) => {
                            if let Some(e) = &change.selection {
                                if let Some(row) =
                                    self.startup_rows.iter_mut().find(|row| row.same_key(e))
                                {
                                    row.clone_from(e);
                                } else {
                                    self.startup_rows.push(e.clone());
                                }
                            } else if let Some(Action::Restore(r)) = &change.undo {
                                self.startup_rows.retain(|e| !e.same_key(&r.entry));
                            }
                            self.startup.clone_from(&change.selection);
                            self.startup_notice = Some(change);
                        }
                        Err(e)
                            if kind == Kind::Startup
                                && e.kind() == std::io::ErrorKind::PermissionDenied =>
                        {
                            self.error=Some("Windows отказала в доступе. Для записи компьютера могут требоваться права администратора; доступно управление через «Параметры Windows».".into());
                        }
                        Err(e) => self.error = Some(e.to_string()),
                        _ => {}
                    }
                    self.load(kind, true);
                    continue;
                }
            };
            self.loading.remove(&kind);
            self.last.insert(kind, Instant::now());
            match result {
                Err(e) => {
                    self.load_errors.insert(kind, e.to_string());
                }
                Ok(()) => {
                    self.load_errors.remove(&kind);
                }
            }
        }
    }
    fn replace_sessions(&mut self, items: Vec<sessions::Session>) {
        if let Some(id) = self.user
            && !self
                .user_rows
                .iter()
                .find(|s| s.id == id)
                .zip(items.iter().find(|s| s.id == id))
                .is_some_and(|(old, new)| old.name == new.name && old.logon_time == new.logon_time)
        {
            self.user = None;
            self.user_process = None;
        }
        self.user_rows = items;
    }
    fn run(&mut self, action: Action) {
        let kind = action.kind();
        if self.busy.is_none() && self.schedule(Job::Act(action)) {
            self.busy = Some(kind);
        }
    }

    pub fn show(&mut self, page: Page, ui: &mut egui::Ui, query: &str, records: &[Record]) {
        self.drain();
        let kind = match page {
            Page::Services => Kind::Services,
            Page::Users => Kind::Users,
            Page::Startup => Kind::Startup,
            Page::History => {
                if crate::appearance::short_page(ui, "history-short", 265., |ui| {
                    self.history.show(ui, query)
                }) && !self.schedule(Job::NetworkHistory)
                {
                    self.history
                        .network_result(Err(std::io::Error::other("Фоновый сбор недоступен.")));
                }
                return;
            }
            _ => return,
        };
        self.load(kind, false);
        if self.loading.contains_key(&kind) || self.busy.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }
        if let Some(interval) = self.cadence {
            ui.ctx().request_repaint_after(interval);
        }
        if let Some(err) = self.error.clone() {
            tm_fluent::notice(
                ui,
                tm_fluent::Tone::Error,
                "Команда не выполнена",
                &err,
                |ui| {
                    if ui.small_button("Закрыть").clicked() {
                        self.error = None;
                    }
                },
            );
        }
        if let Some(err) = self.load_errors.get(&kind).cloned() {
            tm_fluent::notice(
                ui,
                tm_fluent::Tone::Warning,
                "Не удалось обновить список",
                &err,
                |ui| {
                    if ui
                        .add_enabled(!self.foreground_load(kind), egui::Button::new("Повторить"))
                        .clicked()
                    {
                        self.load(kind, true);
                    }
                },
            );
        }
        match kind {
            Kind::Services => crate::appearance::short_page(ui, "services-short", 320., |ui| {
                self.services_page(ui, query, records)
            }),
            Kind::Startup => self.startup_page(ui, query, records),
            Kind::Users => crate::appearance::short_page(ui, "users-short", 365., |ui| {
                self.users_page(ui, query, records)
            }),
        }
        if let Some(action) = self.confirm.clone() {
            let modal =
                egui::Modal::new(egui::Id::new("management-confirm")).show(ui.ctx(), |ui| {
                    ui.set_max_width((ui.ctx().screen_rect().width() - 40.).clamp(1., 420.));
                    egui::ScrollArea::vertical()
                        .max_height((ui.ctx().screen_rect().height() - 104.).max(36.))
                        .show(ui, |ui| ui.label(action.prompt()));
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("Отмена").clicked() {
                            self.confirm = None;
                        }
                        if ui
                            .button(if matches!(action, Action::Remove(_)) {
                                "Убрать запись"
                            } else {
                                "Подтвердить"
                            })
                            .clicked()
                        {
                            self.confirm = None;
                            self.run(action);
                        }
                    });
                });
            if modal.should_close() {
                self.confirm = None;
            }
        }
    }
    fn refresh_button(&mut self, ui: &mut egui::Ui, kind: Kind) {
        let progress = self.foreground_load(kind) || self.busy == Some(kind);
        if ui
            .add_enabled(!progress, egui::Button::new("Обновить"))
            .clicked()
        {
            self.load(kind, true);
        }
        tm_fluent::busy(ui, progress);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reused_session_id_does_not_retarget_the_selected_login() {
        let old = sessions::Session {
            id: 3,
            name: "DOMAIN\\User".into(),
            station: "Console".into(),
            state: 0,
            logon_time: Some(120),
        };
        let mut m = Management {
            user: Some(old.id),
            user_rows: vec![old.clone()],
            ..Default::default()
        };
        m.replace_sessions(vec![old.clone()]);
        assert_eq!(m.user, Some(3));
        m.replace_sessions(vec![sessions::Session {
            logon_time: Some(123),
            ..old
        }]);
        assert_eq!(m.user, None);
    }
    #[test]
    fn qualified_process_owner_matches_an_unqualified_session_but_domains_do_not_alias() {
        let mut r = crate::shell::test_record(8, 3, 1);
        r.user = "WORK\\Анна".into();
        r.session = 2;
        r.memory = Some(512 << 20);
        let mut m = Management::default();
        m.set_cadence(None);
        m.last.insert(Kind::Users, Instant::now());
        let mut s = sessions::Session {
            id: 2,
            name: "анна".into(),
            station: "console".into(),
            state: 0,
            logon_time: Some(10),
        };
        let ctx = egui::Context::default();
        let check = |m: &mut Management, s: &sessions::Session| {
            m.user_rows = vec![s.clone()];
            let out = ctx.run(Default::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    m.show(Page::Users, ui, "", std::slice::from_ref(&r))
                });
            });
            out.shapes
                .iter()
                .any(|v| matches!(&v.shape,egui::Shape::Text(t) if t.galley.job.text=="512,0 МиБ"))
        };
        assert!(check(&mut m, &s));
        s.name = "OTHER\\Анна".into();
        assert!(!check(&mut m, &s));
    }
    #[test]
    fn refresh_progress_does_not_move_the_next_toolbar_action() {
        let ctx = egui::Context::default();
        let mut manager = Management::default();
        for width in [650., 205.] {
            let mut frame = |busy| {
                manager.busy = busy;
                let mut next = egui::Rect::NOTHING;
                let _ = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(width, 180.),
                        )),
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                manager.refresh_button(ui, Kind::Startup);
                                next = ui.button("Параметры Windows").rect;
                            })
                        });
                    },
                );
                next
            };
            let initial = frame(None);
            assert_eq!(frame(Some(Kind::Startup)), initial);
            assert_eq!(frame(None), initial);
        }
    }
}
