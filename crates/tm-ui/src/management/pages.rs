use super::Management;
use super::jobs::{Action, Job, Kind};
use super::table::{Cell, Row, bytes, draw, matches, percent, rate};
use eframe::egui::{self, Ui};
use tm_windows::i18n::{fmt_tr, tr};
use tm_windows::{
    details::Record,
    management::{services, sessions},
};

fn belongs_to(session: &sessions::Session, record: &Record) -> bool {
    if record.session != session.id || record.user.is_empty() {
        return false;
    }
    let (a, b) = if record.user.contains('\\') && session.name.contains('\\') {
        (record.user.as_str(), session.name.as_str())
    } else {
        (
            record.user.rsplit('\\').next().unwrap_or(""),
            session.name.rsplit('\\').next().unwrap_or(""),
        )
    };
    !a.is_empty() && (a.eq_ignore_ascii_case(b) || a.to_lowercase() == b.to_lowercase())
}

impl Management {
    pub(super) fn services_page(&mut self, ui: &mut Ui, query: &str, records: &[Record]) {
        let pid = self.filter_pid;
        let gone = pid.is_some_and(|k| !records.iter().any(|r| r.key == k));
        let visible = |s: &services::Service| {
            !gone
                && pid.is_none_or(|key| key.pid == s.pid)
                && matches(
                    query,
                    &[
                        &s.name,
                        &s.display,
                        &if s.pid == 0 {
                            String::new()
                        } else {
                            s.pid.to_string()
                        },
                        s.state_name(),
                    ],
                )
        };
        let selected = self
            .service_rows
            .iter()
            .find(|s| visible(s) && Some(&s.name) == self.service.as_ref())
            .cloned();
        ui.horizontal_wrapped(|ui| {
            self.refresh_button(ui, Kind::Services);
            let start = selected.as_ref().is_some_and(services::Service::can_start);
            let stop = selected.as_ref().is_some_and(services::Service::can_stop);
            for (title, action, enabled) in [
                ("Запустить", services::Action::Start, start),
                ("Остановить", services::Action::Stop, stop),
                ("Перезапустить", services::Action::Restart, stop),
            ] {
                if ui
                    .add_enabled(
                        enabled
                            && self.busy.is_none()
                            && !self.load_errors.contains_key(&Kind::Services),
                        egui::Button::new(title),
                    )
                    .clicked()
                    && let Some(s) = &selected
                {
                    self.confirm = Some(Action::Service(s.name.clone(), action));
                }
            }
            if ui
                .add_enabled(self.busy.is_none(), egui::Button::new(tr("Открыть службы")))
                .clicked()
            {
                self.run(Action::Console);
            }
            let process = selected
                .as_ref()
                .filter(|s| s.pid != 0)
                .and_then(|s| records.iter().find(|r| r.key.pid == s.pid));
            if ui
                .add_enabled(
                    process.is_some(),
                    egui::Button::new(tr("Перейти к подробностям")),
                )
                .clicked()
            {
                self.go_to_process = process.map(|r| r.key);
            }
            if let Some(pid) = self.filter_pid
                && ui
                    .button(format!("PID {}  ×", pid.pid))
                    .on_hover_text("Показать все службы")
                    .clicked()
            {
                self.filter_pid = None;
            }
        });
        let rows: Vec<_> = self
            .service_rows
            .iter()
            .filter(|s| visible(s))
            .map(|s| Row {
                key: s.name.clone(),
                cells: vec![
                    Cell::text(&s.name),
                    Cell::metric((s.pid != 0).then_some(s.pid as f64), |n| n.to_string()),
                    Cell::text(s.state_name()),
                    Cell::text(&s.display),
                ],
            })
            .collect();
        if rows.is_empty()
            && !self.foreground_load(Kind::Services)
            && !self.load_errors.contains_key(&Kind::Services)
        {
            tm_fluent::notice(
                ui,
                tm_fluent::Tone::Info,
                "Подходящие службы не найдены.",
                if gone {
                    "Выбранного экземпляра процесса больше нет."
                } else {
                    ""
                },
                |ui| {
                    if (pid.is_some() || !query.is_empty())
                        && ui.button(tr("Показать все службы")).clicked()
                    {
                        self.clear_search = true;
                        self.filter_pid = None;
                    }
                },
            );
        }
        if let Some(name) = draw(
            ui,
            "service-list",
            &[
                ("Имя", 220.),
                ("PID", 70.),
                ("Состояние", 125.),
                ("Отображаемое имя", 250.),
            ],
            rows,
            &mut self.sort_services,
            self.service.as_ref(),
            ui.available_height() - if selected.is_some() { 66. } else { 0. },
        ) && self.service.as_ref() != Some(&name)
        {
            self.service = Some(name.clone());
            self.description = None;
            if !self.schedule(Job::Description(name.clone(), ui.ctx().clone())) {
                self.description = Some((name, Err("Фоновый сбор недоступен.".into())));
            }
        }
        if let Some(s) = self
            .service_rows
            .iter()
            .find(|s| visible(s) && self.service.as_ref() == Some(&s.name))
        {
            ui.separator();
            ui.add(egui::Label::new(egui::RichText::new(&s.display).strong()).truncate())
                .on_hover_text(&s.display);
            match self
                .description
                .as_ref()
                .filter(|(name, _)| name == &s.name)
                .map(|(_, r)| r)
            {
                Some(Ok(text)) if !text.is_empty() => {
                    egui::ScrollArea::vertical()
                        .id_salt(("service-description", &s.name))
                        .max_height(ui.available_height().max(20.))
                        .show(ui, |ui| {
                            ui.add(egui::Label::new(text).wrap().selectable(true));
                        });
                }
                Some(Ok(_)) => {
                    ui.weak(tr("Описание не задано."));
                }
                Some(Err(e)) => {
                    ui.colored_label(
                        ui.visuals().warn_fg_color,
                        fmt_tr("Не удалось прочитать описание: {0}", &[e.to_string()]),
                    );
                }
                None => {
                    ui.weak(tr("Читаем описание службы…"));
                }
            }
        }
    }

    pub(super) fn users_page(&mut self, ui: &mut Ui, query: &str, records: &[Record]) {
        let visible = |s: &sessions::Session| {
            matches(
                query,
                &[&s.name, &s.station, &s.id.to_string(), s.state_name()],
            )
        };
        let selected = self
            .user_rows
            .iter()
            .find(|s| visible(s) && self.user == Some(s.id))
            .cloned();
        ui.horizontal_wrapped(|ui| {
            self.refresh_button(ui, Kind::Users);
            let can_act = self.busy.is_none()
                && !self.load_errors.contains_key(&Kind::Users)
                && selected.as_ref().is_some_and(|s| s.logon_time.is_some());
            for (label, sign_out) in [("Отключить", false), ("Выйти из системы", true)]
            {
                if ui
                    .add_enabled(
                        can_act
                            && (sign_out
                                || selected
                                    .as_ref()
                                    .is_some_and(sessions::Session::can_disconnect)),
                        egui::Button::new(label),
                    )
                    .clicked()
                    && let Some(s) = selected.clone()
                {
                    self.confirm = Some(Action::Session(s, sign_out));
                }
            }
        });
        let rows: Vec<_> = self
            .user_rows
            .iter()
            .filter(|s| visible(s))
            .map(|s| {
                let procs: Vec<_> = records.iter().filter(|r| belongs_to(s, r)).collect();
                let sum = |metric: fn(&Record) -> Option<f64>, format: fn(f64) -> String| {
                    Cell::subtotal(procs.iter().map(|r| metric(r)), format)
                };
                Row {
                    key: s.id,
                    cells: vec![
                        Cell::text(&s.name),
                        Cell::metric(Some(s.id as f64), |v| v.to_string()),
                        Cell::text(s.state_name()),
                        Cell::text(&s.station),
                        Cell::metric(Some(procs.len() as f64), |n| n.to_string()),
                        sum(|r| r.cpu, percent),
                        sum(|r| r.memory.map(|v| v as f64), bytes),
                        sum(|r| r.disk_bps, rate),
                        sum(
                            |r| r.network_bps,
                            |v| tm_windows::performance::Unit::BitsPerSecond.format(Some(v * 8.)),
                        ),
                    ],
                }
            })
            .collect();
        if rows.is_empty()
            && !self.foreground_load(Kind::Users)
            && !self.load_errors.contains_key(&Kind::Users)
        {
            tm_fluent::notice(
                ui,
                tm_fluent::Tone::Info,
                "Подходящие сеансы не найдены.",
                "",
                |ui| {
                    if !query.is_empty() && ui.button(tr("Очистить поиск")).clicked() {
                        self.clear_search = true;
                    }
                },
            );
        }
        let max_height = if selected.is_some() {
            ui.available_height() * 0.38
        } else {
            ui.available_height()
        };
        if let Some(id) = draw(
            ui,
            "user-list",
            &[
                ("Пользователь", 185.),
                ("ID", 45.),
                ("Состояние", 95.),
                ("Сеанс", 80.),
                ("Процессы", 80.),
                ("ЦП", 70.),
                ("Память", 85.),
                ("Диск", 85.),
                ("Сеть", 85.),
            ],
            rows,
            &mut self.sort_users,
            self.user.as_ref(),
            max_height,
        ) {
            if self.user != Some(id) {
                self.user_process = None;
            }
            self.user = Some(id);
        }
        if let Some(s) = self
            .user_rows
            .iter()
            .find(|s| visible(s) && self.user == Some(s.id))
        {
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                ui.strong(fmt_tr("Процессы пользователя {0}", &[s.name.clone()]));
                let process = records
                    .iter()
                    .find(|r| belongs_to(s, r) && self.user_process == Some(r.key));
                if ui
                    .add_enabled(
                        process.is_some(),
                        egui::Button::new(tr("Перейти к подробностям")),
                    )
                    .clicked()
                {
                    self.go_to_process = process.map(|r| r.key);
                }
            });
            let rows: Vec<_> = records
                .iter()
                .filter(|r| belongs_to(s, r))
                .map(|r| Row {
                    key: r.key,
                    cells: vec![
                        Cell::text(&r.name),
                        Cell::metric(Some(r.key.pid as f64), |v| v.to_string()),
                        Cell::metric(r.cpu, percent),
                        Cell::metric(r.memory.map(|v| v as f64), bytes),
                    ],
                })
                .collect();
            if rows.is_empty() {
                ui.weak(tr("В этом сеансе нет видимых процессов."));
            }
            if let Some(key) = draw(
                ui,
                "user-processes",
                &[("Имя", 200.), ("PID", 80.), ("ЦП", 90.), ("Память", 100.)],
                rows,
                &mut self.sort_processes,
                self.user_process.as_ref(),
                ui.available_height() - 10.,
            ) {
                self.user_process = Some(key);
            }
        }
    }
}
