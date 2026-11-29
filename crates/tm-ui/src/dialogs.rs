mod gpu;
mod native;
mod placement;
pub(crate) use native::pick_cpuz;
mod worker;

use crate::shell::Action;
use eframe::egui::{self, *};
use std::io;
use tm_core::ProcessKey;
use tm_windows::details::{Record, actions};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
use worker::Worker;

enum Reply {
    Complete,
    Changed,
    Switched,
    Picked(Option<String>),
    Placement(placement::Update),
    Gpu(Box<tm_windows::details::gpu_preference::Profile>, bool),
    Chain(String, Vec<String>),
}

enum Dialog {
    Run {
        command: String,
        admin: bool,
        focus: bool,
    },
    Confirm {
        action: Action,
        title: &'static str,
        body: String,
        button: &'static str,
        skip_next: bool,
    },
    Placement(Box<placement::View>),
    Gpu(Box<gpu::View>),
    Chain(String, Vec<String>),
    Error(String),
}
#[cfg(test)]
mod regression;

pub struct Dialogs {
    pub confirm_efficiency: bool,
    pub minimize_on_switch: bool,
    worker: Option<Worker>,
    dialog: Option<Dialog>,
    busy: bool,
    run_error: Option<String>,
}
pub enum FileCommand {
    Reveal(String),
    Properties(String),
    StartupBackups,
}

impl Default for Dialogs {
    fn default() -> Self {
        Self {
            confirm_efficiency: true,
            minimize_on_switch: false,
            worker: None,
            dialog: None,
            busy: false,
            run_error: None,
        }
    }
}

fn changed(result: io::Result<()>) -> io::Result<Reply> {
    result.map(|()| Reply::Changed)
}

impl Dialogs {
    pub fn open_file(&mut self, cmd: FileCommand, ctx: &Context) {
        self.perform(ctx, move || {
            match cmd {
                FileCommand::Reveal(p) => actions::show_file(&p)?,
                FileCommand::Properties(p) => {
                    if !std::path::Path::new(&p).is_file() {
                        return Err(io::Error::other("Файл больше недоступен."));
                    }
                    actions::shell("properties", &p, "")?;
                }
                FileCommand::StartupBackups => {
                    let folder = tm_windows::management::startup::backup_directory()?;
                    actions::shell("open", &folder.to_string_lossy(), "")?;
                }
            }
            Ok(Reply::Complete)
        });
    }
    fn perform(
        &mut self,
        ctx: &Context,
        work: impl FnOnce() -> io::Result<Reply> + Send + 'static,
    ) {
        if self.busy {
            return;
        }
        let res = (|| {
            if self.worker.is_none() {
                self.worker = Some(Worker::start()?);
            }
            self.worker
                .as_ref()
                .expect("worker initialized")
                .post(ctx, work)
        })();
        match res {
            Ok(()) => self.busy = true,
            Err(e) => {
                self.worker = None;
                self.failed(e);
            }
        }
    }

    pub fn dispatch(&mut self, action: Action, records: &[Record], ctx: &egui::Context) {
        if self.busy || self.dialog.is_some() {
            return;
        }
        let name = |key: ProcessKey| {
            records
                .iter()
                .find(|r| r.key == key)
                .map(|r| r.name.clone())
                .unwrap_or_else(|| "имя недоступно".into())
        };
        let confirm = |action: Action, title, body: String, button| Dialog::Confirm {
            action,
            title,
            body,
            button,
            skip_next: false,
        };
        match action {
            Action::Run => {
                self.run_error = None;
                self.dialog = Some(Dialog::Run {
                    command: String::new(),
                    admin: false,
                    focus: true,
                })
            }
            Action::End(key) => {
                self.dialog = Some(confirm(
                    action,
                    "Завершить задачу?",
                    format!(
                        "Завершить «{}» (PID {})? Несохранённые данные могут быть потеряны.",
                        name(key),
                        key.pid
                    ),
                    "Завершить задачу",
                ))
            }
            Action::EndTree(key) => {
                self.dialog = Some(confirm(
                    action,
                    "Завершить дерево процессов?",
                    format!(
                        "Завершить «{}» (PID {}) и его дочерние процессы? Несохранённые данные могут быть потеряны.",
                        name(key),
                        key.pid
                    ),
                    "Завершить дерево",
                ))
            }
            Action::Virtualization(key, on) => {
                self.dialog = Some(confirm(
                    action,
                    "Виртуализация UAC",
                    format!(
                        "{} перенаправление записи в файлы и реестр для «{}» (PID {})?",
                        if on {
                            "Включить"
                        } else {
                            "Отключить"
                        },
                        name(key),
                        key.pid
                    ),
                    "Применить",
                ));
            }
            Action::Priority(key, class) => {
                self.dialog = Some(confirm(
                    action,
                    "Изменить приоритет?",
                    format!(
                        "Назначить процессу «{}» (PID {}) приоритет «{}»? Это может повлиять на работу других приложений.",
                        name(key),
                        key.pid,
                        crate::shell::priority_name(class)
                    ),
                    "Изменить приоритет",
                ))
            }
            Action::Efficiency(key, true) if self.confirm_efficiency => {
                self.dialog = Some(confirm(
                    action,
                    "Включить режим эффективности?",
                    format!(
                        "Windows снизит приоритет процесса «{}» (PID {}) и ограничит использование им ресурсов процессора.",
                        name(key),
                        key.pid
                    ),
                    "Включить",
                ))
            }
            Action::Efficiency(..) => self.run_confirmed(ctx, action),
            Action::Analyze(key) => {
                let label = format!("{} · PID {}", name(key), key.pid);
                self.perform(ctx, move || {
                    Ok(Reply::Chain(label, tm_windows::details::wait_chain(key)?))
                });
            }
            Action::Affinity(key) | Action::Threads(key) => {
                let view =
                    placement::View::new(key, name(key), matches!(action, Action::Threads(_)));
                let request = view.reload();
                self.dialog = Some(Dialog::Placement(Box::new(view)));
                self.perform(ctx, move || request.run().map(Reply::Placement));
            }
            Action::GpuPreference(key) => self.perform(ctx, move || gpu::Request::Load(key).run()),
            Action::Location(key) => self.perform(ctx, move || {
                actions::location(key).map(|()| Reply::Complete)
            }),
            Action::Properties(key) => self.perform(ctx, move || {
                actions::properties(key).map(|()| Reply::Complete)
            }),
            Action::SwitchTo(key) => self.perform(ctx, move || {
                actions::switch_to(key).map(|()| Reply::Switched)
            }),
            Action::SearchOnline(key) => {
                if let Some(record) = records.iter().find(|r| r.key == key) {
                    let url = native::search_url(&record.name);
                    self.perform(ctx, move || {
                        actions::shell("open", &url, "").map(|()| Reply::Complete)
                    });
                }
            }
            Action::OpenNative => self.perform(ctx, || {
                actions::shell("open", &native::task_manager_path()?, "").map(|()| Reply::Complete)
            }),
            Action::Refresh
            | Action::GoServices(_)
            | Action::Copy(_)
            | Action::ToggleUpdates
            | Action::Hardware(..)
            | Action::Snapshots => {}
        }
    }

    fn run_confirmed(&mut self, ctx: &Context, action: Action) {
        self.perform(ctx, move || {
            changed(match action {
                Action::End(key) => tm_windows::end_process(key),
                Action::EndTree(key) => actions::end_tree(key),
                Action::Efficiency(key, on) => actions::set_efficiency(key, on),
                Action::Priority(key, class) => actions::priority(key, class),
                Action::Virtualization(key, on) => {
                    tm_windows::details::virtualization::set_virtualization(key, on)
                }
                _ => Err(io::Error::other("Недопустимая команда.")),
            })
        });
    }

    fn failed(&mut self, e: io::Error) {
        if let Some(Dialog::Placement(view)) = &mut self.dialog {
            view.failed(e);
        } else if let Some(Dialog::Gpu(view)) = &mut self.dialog {
            view.failed(e);
        } else if let Some(Dialog::Run { focus, .. }) = &mut self.dialog {
            *focus = true;
            if e.raw_os_error() != Some(1223) {
                self.run_error = Some(e.to_string());
            }
        } else {
            self.dialog = Some(Dialog::Error(e.to_string()));
        }
    }
    fn receive(&mut self, ctx: &Context) -> bool {
        if !self.busy {
            return false;
        }
        let Some(result) = self.worker.as_ref().and_then(Worker::result) else {
            return false;
        };
        self.busy = false;
        match result {
            Err(e) => self.failed(e),
            Ok(Reply::Complete) => {}
            Ok(Reply::Switched) => {
                if self.minimize_on_switch {
                    ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
                }
            }
            Ok(Reply::Changed) => {
                self.dialog = None;
                self.run_error = None;
                return true;
            }
            Ok(Reply::Gpu(profile, saved)) => {
                self.dialog = Some(Dialog::Gpu(Box::new(gpu::View::new(*profile, saved))));
                return saved;
            }
            Ok(Reply::Picked(result)) => {
                if let Some(Dialog::Run { command, focus, .. }) = &mut self.dialog {
                    *focus = true;
                    if let Some(path) = result {
                        *command = path;
                        self.run_error = None;
                    }
                }
            }
            Ok(Reply::Chain(name, lines)) => self.dialog = Some(Dialog::Chain(name, lines)),
            Ok(Reply::Placement(update)) => {
                if let Some(Dialog::Placement(view)) = &mut self.dialog {
                    return view.accept(update);
                }
            }
        }
        false
    }

    pub fn show(&mut self, ctx: &egui::Context) -> bool {
        let refresh = self.receive(ctx);
        if self.busy {
            Modal::new(Id::new("pending-process-command")).show(ctx, |ui| {
                ui.horizontal(|ui| {
                    tm_fluent::busy(ui, true);
                    ui.label("Выполнение команды…");
                });
            });
            return refresh;
        }
        let Some(mut dialog) = self.dialog.take() else {
            return refresh;
        };
        let mut choice = Choice::Keep;
        let kind = std::mem::discriminant(&dialog);
        let response = Modal::new(Id::new(("process-command-dialog", kind))).show(ctx, |ui| {
            let max_width = if matches!(dialog, Dialog::Placement(_) | Dialog::Gpu(_)) {
                550.
            } else {
                410.
            };
            ui.set_width((ctx.screen_rect().width() - 44.).clamp(1., max_width));
            let height = (ctx.screen_rect().height() - 46.).max(40.);
            ui.set_max_height(height);
            ScrollArea::vertical()
                .id_salt(("command-content", kind))
                .auto_shrink([false, true])
                .max_height(height)
                .show(ui, |ui| match &mut dialog {
                    Dialog::Run {
                        command,
                        admin,
                        focus,
                    } => {
                        ui.heading("Запустить новую задачу");
                        ui.add_space(6.0);
                        ui.label("Имя программы, документа, папки или интернет-ресурса");
                        let edit = ui.add(
                            TextEdit::singleline(command)
                                .desired_width(f32::INFINITY)
                                .hint_text("Например, notepad.exe"),
                        );
                        if *focus {
                            edit.request_focus();
                            *focus = false;
                        }
                        if edit.changed() {
                            self.run_error = None;
                        }
                        if let Some(err) = &self.run_error {
                            ui.colored_label(ui.visuals().error_fg_color, err);
                        }
                        let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                        ui.checkbox(admin, "Создать задачу с правами администратора");
                        ui.add_space(10.0);
                        ui.horizontal_wrapped(|ui| {
                            if ui.button("Обзор…").clicked() {
                                choice = Choice::Browse;
                            }
                            ui.horizontal_wrapped(|ui| {
                                if ui.button("Отмена").clicked() {
                                    choice = Choice::Close;
                                }
                                if tm_fluent::accent_button(
                                    ui,
                                    "Запустить",
                                    !command.trim().is_empty(),
                                )
                                .clicked()
                                    || (enter && !command.trim().is_empty())
                                {
                                    choice = Choice::Run(command.clone(), *admin);
                                }
                            });
                        });
                    }
                    Dialog::Confirm {
                        action,
                        title,
                        body,
                        button,
                        skip_next,
                    } => {
                        ui.heading(*title);
                        ui.add_space(5.0);
                        ui.label(body.as_str());
                        if matches!(action, Action::Efficiency(_, true)) {
                            ui.checkbox(skip_next, "Больше не спрашивать");
                        }
                        ui.add_space(10.0);
                        ui.horizontal_wrapped(|ui| {
                            if ui.button("Отмена").clicked() {
                                choice = Choice::Close;
                            }
                            if ui.button(*button).clicked() {
                                choice = Choice::Confirm(action.clone(), *skip_next);
                            }
                        });
                    }
                    Dialog::Placement(view) => choice = view.show(ui, height),
                    Dialog::Gpu(view) => choice = view.show(ui),
                    Dialog::Chain(name, lines) => {
                        ui.heading("Анализ цепочки ожидания");
                        ui.label(name.as_str());
                        ui.separator();
                        ScrollArea::vertical()
                            .id_salt(("wait-chain", &*name))
                            .max_height((ctx.screen_rect().height() - 155.).clamp(35., 330.))
                            .show(ui, |ui| {
                                if lines.is_empty() {
                                    ui.label("Цепочки ожидания не обнаружены.");
                                }
                                for line in lines.iter() {
                                    ui.label(line.as_str());
                                }
                            });
                        ui.horizontal_wrapped(|ui| {
                            if ui.button("Закрыть").clicked() {
                                choice = Choice::Close;
                            }
                            if !lines.is_empty() {
                                crate::appearance::copy_button(
                                    ui,
                                    "wait-chain-copy",
                                    "Копировать цепочку",
                                    || format!("{name}\r\n{}", lines.join("\r\n")),
                                );
                            }
                        });
                    }
                    Dialog::Error(message) => {
                        ui.heading("Не удалось выполнить команду");
                        ui.label(message.as_str());
                        ui.add_space(7.0);
                        ui.horizontal_wrapped(|ui| {
                            if ui.button("Закрыть").clicked() {
                                choice = Choice::Close;
                            }
                            crate::appearance::copy_button(
                                ui,
                                "error-copy",
                                "Копировать ошибку",
                                || message.clone(),
                            );
                        });
                    }
                });
        });
        if matches!(choice, Choice::Keep) && response.should_close() {
            choice = Choice::Close;
        }
        match choice {
            Choice::Keep => self.dialog = Some(dialog),
            Choice::Close => {}
            Choice::Browse => {
                self.dialog = Some(dialog);
                let owner = unsafe { GetActiveWindow() } as isize;
                self.perform(ctx, move || native::browse(owner).map(Reply::Picked));
            }
            Choice::Run(command, admin) => {
                self.dialog = Some(dialog);
                self.run_error = None;
                self.perform(ctx, move || {
                    let (file, args) = native::parse_command(&command)?;
                    actions::shell(if admin { "runas" } else { "open" }, &file, &args)
                        .map(|()| Reply::Changed)
                });
            }
            Choice::Confirm(action, skip_next) => {
                if skip_next && matches!(action, Action::Efficiency(_, true)) {
                    self.confirm_efficiency = false;
                }
                self.run_confirmed(ctx, action);
            }
            Choice::Placement(request) => {
                self.dialog = Some(dialog);
                self.perform(ctx, move || request.run().map(Reply::Placement))
            }
            Choice::Gpu(request) => {
                self.dialog = Some(dialog);
                self.perform(ctx, move || request.run())
            }
        }
        refresh
    }
}

enum Choice {
    Keep,
    Close,
    Browse,
    Run(String, bool),
    Confirm(Action, bool),
    Placement(placement::Request),
    Gpu(gpu::Request),
}
