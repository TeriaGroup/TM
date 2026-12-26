use super::{
    Management,
    jobs::{Action, Kind},
    table::{self, Cell, Row},
};
use crate::dialogs::FileCommand;
use eframe::egui::{self, Key, Modifiers, RichText, Ui};
use tm_windows::i18n::{fmt_tr, tr};
use tm_windows::{details::Record, management::startup::Entry};
mod layout;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum State {
    #[default]
    All,
    On,
    Off,
    Unknown,
}
impl State {
    fn matches(self, on: Option<bool>) -> bool {
        match self {
            Self::All => true,
            Self::On => on == Some(true),
            Self::Off => on == Some(false),
            Self::Unknown => on.is_none(),
        }
    }
}
#[derive(Default, PartialEq, Eq)]
pub(super) struct Filters {
    state: State,
    source: Option<&'static str>,
    personal: bool,
}
impl Filters {
    fn matches(&self, e: &Entry, query: &str) -> bool {
        self.state.matches(e.enabled) && self.scope_matches(e, query)
    }
    fn scope_matches(&self, e: &Entry, query: &str) -> bool {
        if self.source.is_some_and(|s| s != e.category()) || self.personal && !e.personal() {
            return false;
        }
        if query.trim().is_empty() {
            return true;
        }
        let fields = [
            &*e.name,
            &e.publisher,
            &e.command,
            e.origin(),
            e.target.file.as_deref().unwrap_or(""),
            e.state_label(),
            e.impact.map_or("", |i| i.label()),
        ];
        let terms = query.split_whitespace().map(str::to_lowercase);
        let text = fields.join("\n").to_lowercase();
        terms.into_iter().all(|t| text.contains(&t))
    }
    fn show(&mut self, ui: &mut Ui, entries: &[Entry], query: &str) {
        let mut counts = [0usize; 3];
        for e in entries.iter().filter(|e| self.scope_matches(e, query)) {
            counts[match e.enabled {
                Some(true) => 0,
                Some(false) => 1,
                None => 2,
            }] += 1;
        }
        let [on, off, unknown] = counts;
        ui.horizontal_wrapped(|ui| {
            for (state, label, n) in [
                (State::All, "Все", on + off + unknown),
                (State::On, "Включены", on),
                (State::Off, "Отключены", off),
                (State::Unknown, "Неизвестно", unknown),
            ] {
                if n > 0 || state != State::Unknown || self.state == state {
                    ui.selectable_value(&mut self.state, state, format!("{label}  {n}"));
                }
            }
            egui::ComboBox::from_id_salt("startup-source")
                .selected_text(self.source.unwrap_or("Все источники"))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.source, None, tr("Все источники"));
                    for v in ["Реестр", "Папки", "Пакеты"] {
                        ui.selectable_value(&mut self.source, Some(v), v);
                    }
                });
            ui.checkbox(&mut self.personal, tr("Только мои записи"))
                .on_hover_text("Пользовательский Run и личная папка автозагрузки");
        });
    }
}
fn toggle(e: &Entry) -> Option<Action> {
    if e.policy {
        return None;
    }
    if e.uses_windows_settings() {
        Some(Action::StartupSettings)
    } else {
        e.enabled.map(|on| Action::Startup(e.clone(), !on))
    }
}
fn toggle_label(e: Option<&Entry>) -> &'static str {
    match e {
        Some(v) if v.policy => "Управляется политикой",
        Some(v) if v.uses_windows_settings() => "Изменить в Windows",
        Some(v) if v.enabled == Some(false) => "Включить при входе",
        Some(v) if v.enabled == Some(true) => "Отключить при входе",
        _ => "Изменить запуск",
    }
}
fn impact(e: &Entry) -> Cell {
    e.impact.map_or_else(
        || Cell::unavailable("Windows ещё не предоставила замер ЦП и диска при входе."),
        |i| Cell::ranked(f64::from(i.rank()), i.label()),
    )
}
fn startup_row(e: &Entry, busy: bool) -> Row<Entry> {
    let publisher = if e.publisher.is_empty() {
        Cell::unavailable("Издатель не указан в файле или манифесте приложения.")
    } else {
        Cell::text(&e.publisher)
    };
    let state = e.enabled.map_or_else(
        || {
            let mut c = Cell::unavailable("Не удалось прочитать состояние записи.");
            c.text = e.state_label().into();
            c
        },
        |s| {
            let hint = if e.policy {
                "Состояние задано политикой Windows"
            } else if busy {
                "Дождитесь завершения команды"
            } else {
                toggle_label(Some(e))
            };
            Cell::state(e.state_label(), s, !busy && !e.policy, hint)
        },
    );
    Row {
        key: e.clone(),
        cells: vec![
            Cell::text(&e.name),
            publisher,
            state,
            impact(e),
            Cell::text(e.origin()),
        ],
    }
}
impl Management {
    pub(super) fn startup_page(&mut self, ui: &mut Ui, query: &str, records: &[Record]) {
        egui::ScrollArea::vertical()
            .id_salt("startup-workspace")
            .scroll_source(crate::appearance::table_scroll_source(ui))
            .auto_shrink([false, false])
            .show_viewport(ui, |ui, viewport| {
                let bottom = ui.next_widget_position().y + viewport.height();
                self.startup_body(ui, query, records, bottom);
            });
    }
    fn startup_body(&mut self, ui: &mut Ui, query: &str, records: &[Record], bottom: f32) {
        let busy = self.busy.is_some() || self.confirm.is_some();
        self.startup_filter.show(ui, &self.startup_rows, query);
        let mut rows: Vec<_> = self
            .startup_rows
            .iter()
            .filter(|e| self.startup_filter.matches(e, query))
            .map(|e| startup_row(e, busy))
            .collect();
        table::sort_rows(&mut rows, self.sort_startup);
        let selected = rows
            .iter()
            .find(|r| self.startup.as_ref().is_some_and(|e| e.same_key(&r.key)))
            .map(|r| r.key.clone());
        self.startup_toolbar(ui, selected.as_ref(), busy);
        let active_filter = self.startup_filter != Filters::default() || !query.trim().is_empty();
        self.startup_feedback(ui, rows.len(), active_filter, busy);
        if rows.is_empty() {
            ui.add_space(12.);
            let message = if self.foreground_load(Kind::Startup) {
                "Читаем записи автозагрузки…"
            } else if active_filter {
                "Нет совпадений. Измените поиск или сбросьте фильтры."
            } else {
                "В доступных источниках приложений автозагрузки нет."
            };
            ui.label(message);
            return;
        }
        let (mut list, mut details) = layout::panes(ui, bottom);
        let height = list.available_height();
        self.startup_table(&mut list, &rows, selected.as_ref(), height);
        egui::ScrollArea::vertical()
            .id_salt((
                "startup-details",
                self.startup.as_ref().map(|e| e.registration()),
            ))
            .scroll_source(crate::appearance::table_scroll_source(&details))
            .auto_shrink([false, false])
            .show(&mut details, |ui| {
                self.startup_details(ui, &rows, records);
            });
    }
    fn startup_toolbar(&mut self, ui: &mut Ui, selected: Option<&Entry>, busy: bool) {
        let action = selected.and_then(toggle);
        ui.horizontal_wrapped(|ui|{
                if ui.add_enabled(!busy&&action.is_some(),egui::Button::new(toggle_label(selected)).min_size(egui::vec2(134.,30.)))
                    .on_hover_text("Меняет запуск при следующем входе. Работающее приложение не закрывается.").on_disabled_hover_text("Выберите запись с доступным состоянием.").clicked() && let Some(action)=action{self.run(action);}
                if ui.add_enabled(!busy&&selected.is_some_and(Entry::removable),egui::Button::new(tr("Убрать запись…")))
                    .on_hover_text("Сохранить резервную копию и убрать личную регистрацию. Приложение останется установленным.").on_disabled_hover_text("Можно убрать личную запись реестра или ярлык из личной папки. Другие записи можно отключить.").clicked()
                    && let Some(e)=selected {self.confirm=Some(Action::Remove(e.clone()));}
                self.refresh_button(ui,Kind::Startup);
                 if ui.add_enabled(!busy,egui::Button::new(tr("Параметры Windows"))).clicked(){self.run(Action::StartupSettings);}
                if ui.button(tr("Резервные копии")).on_hover_text("Открыть папку сохранённых регистраций и ярлыков в проводнике.").clicked(){self.file_command=Some(FileCommand::StartupBackups);}
            });
    }
    fn startup_feedback(&mut self, ui: &mut Ui, count: usize, active_filter: bool, busy: bool) {
        ui.horizontal_wrapped(|ui|{
                ui.label(RichText::new(fmt_tr("Показано {0} из {1}", &[count.to_string(), self.startup_rows.len().to_string()])).small());
                if let Some(ms)=self.bios_ms {ui.weak(fmt_tr("Последнее время BIOS: {0} с", &[format!("{:.1}", f64::from(ms)/1000.).replace('.', if tm_windows::i18n::current() == tm_windows::i18n::Lang::Ru { "," } else { "." })])).on_hover_text(tr("Время инициализации оборудования прошивкой. Программы автозагрузки выполняются позже."));}
                if active_filter && ui.button(tr("Сбросить фильтры")).clicked(){self.startup_filter=Default::default();self.clear_search=true;}
                if self.busy==Some(Kind::Startup){ui.label(tr("Windows выполняет команду…"));}
            });
        let mut next = None;
        let mut dismiss = false;
        if let Some(note) = &self.startup_notice {
            ui.horizontal_wrapped(|ui| {
                ui.label(&note.message);
                if let Some(undo) = &note.undo
                    && ui
                        .add_enabled(!busy, egui::Button::new(tr("Отменить изменение")))
                        .clicked()
                {
                    next = Some(undo.clone());
                }
                if let Some(p) = &note.backup
                    && ui.button(tr("Показать копию")).clicked()
                {
                    self.file_command = Some(FileCommand::Reveal(p.display().to_string()));
                }
                dismiss = ui.small_button("Скрыть").clicked();
            });
        }
        if dismiss {
            self.startup_notice = None;
        }
        if let Some(cmd) = next {
            self.run(cmd);
        }
        if !self.startup_issues.is_empty() {
            egui::CollapsingHeader::new(fmt_tr(
                "Недоступные источники: {0}",
                &[self.startup_issues.len().to_string()],
            ))
            .id_salt("startup-issues")
            .show(ui, |ui| {
                for issue in &self.startup_issues {
                    ui.label(issue);
                }
            });
        }
    }
    fn startup_table(
        &mut self,
        ui: &mut Ui,
        rows: &[Row<Entry>],
        selected: Option<&Entry>,
        height: f32,
    ) {
        let busy = self.busy.is_some() || self.confirm.is_some();
        let mut action = None;
        let mut remove = None;
        let mut menu = |ui: &mut Ui, e: &Entry| {
            ui.strong(&e.name);
            ui.separator();
            if ui
                .add_enabled(
                    !busy && toggle(e).is_some(),
                    egui::Button::new(toggle_label(Some(e))),
                )
                .clicked()
            {
                action = toggle(e);
                ui.close();
            }
            if ui.button(tr("Копировать команду")).clicked() {
                ui.ctx().copy_text(e.command.clone());
                ui.close();
            }
            if ui.button(tr("Копировать сведения")).clicked() {
                ui.ctx().copy_text(e.summary());
                ui.close();
            }
            if let Some(path) = e.item_path()
                && ui
                    .add_enabled(
                        e.target.present != Some(false),
                        egui::Button::new(tr("Расположение файла")),
                    )
                    .clicked()
            {
                self.file_command = Some(FileCommand::Reveal(path.into()));
                ui.close();
            }
            if ui
                .add_enabled(
                    e.removable() && !busy,
                    egui::Button::new(tr("Убрать запись…")),
                )
                .clicked()
            {
                remove = Some(e.clone());
                ui.close();
            }
        };
        let (picked, switched) = table::draw_interactive(
            ui,
            "startup-list",
            &[
                ("Имя", 265.),
                ("Издатель", 174.),
                ("Состояние", 145.),
                ("Влияние на запуск", 140.),
                ("Источник", 155.),
            ],
            rows,
            &mut self.sort_startup,
            selected,
            height,
            Some(table::ContextMenu {
                identity: |e| egui::Id::new((e.origin(), e.registration(), &e.command)),
                show: &mut menu,
            }),
        );
        if let Some(e) = picked {
            if self.startup.as_ref().is_none_or(|old| !old.same_key(&e)) {
                self.chosen_pid = None;
            }
            self.startup = Some(e);
        }
        if let Some(e) = switched {
            action = toggle(&e);
        }
        let focus = ui.make_persistent_id("startup-list").with("rows");
        if let Some(e) = self
            .startup
            .as_ref()
            .filter(|e| rows.iter().any(|r| r.key.same_key(e)))
            && !busy
            && !egui::Popup::is_any_open(ui.ctx())
            && ui.memory(|m| m.top_modal_layer().is_none() && m.has_focus(focus))
        {
            if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Space)) {
                action = toggle(e);
            }
            if e.removable() && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Delete)) {
                remove = Some(e.clone());
            }
            if crate::appearance::take_copy(ui.ctx()) {
                ui.ctx().copy_text(e.summary());
            }
        }
        if let Some(e) = remove {
            self.confirm = Some(Action::Remove(e));
        } else if let Some(a) = action {
            self.run(a);
        }
    }
    fn startup_details(&mut self, ui: &mut Ui, rows: &[Row<Entry>], records: &[Record]) {
        let Some(e) = rows
            .iter()
            .find(|r| self.startup.as_ref().is_some_and(|s| s.same_key(&r.key)))
            .map(|r| &r.key)
        else {
            ui.weak(tr("Нажмите на состояние в строке, чтобы изменить запуск при входе. Выберите имя для сведений и работающих процессов."));
            return;
        };
        ui.separator();
        ui.heading(&e.name);
        ui.label(format!("{} · {}", e.origin(), e.state_label()));
        if e.policy {
            ui.label(tr("Состояние установлено политикой Windows."));
        } else if e.uses_windows_settings() {
            ui.label(tr(
                "Запуск этой пакетной задачи меняется в параметрах Windows.",
            ));
        }
        if let Some(at) = &e.disabled_at {
            ui.label(fmt_tr("Отключено: {0}", &[at.clone()]));
        }
        if let Some(i) = e.impact {
            ui.label(fmt_tr(
                "При входе: ЦП {0} мс · диск {1}",
                &[
                    format!("{:.0}", i.cpu_us as f64 / 1000.),
                    table::bytes(i.disk_bytes as f64),
                ],
            ));
        }
        ui.add_space(4.);
        ui.label(RichText::new("Команда запуска").strong());
        ui.add(
            egui::Label::new(RichText::new(&e.command).monospace())
                .wrap()
                .selectable(true),
        );
        if e.target.present == Some(false) {
            ui.colored_label(ui.visuals().warn_fg_color, "Целевой файл не найден.");
        }
        if let Some(p) = &e.target.file
            && p != &e.command
        {
            ui.add(
                egui::Label::new(fmt_tr("Файл: {0}", &[p.clone()]))
                    .wrap()
                    .selectable(true),
            );
        }
        ui.horizontal_wrapped(|ui| {
            crate::appearance::copy_button(
                ui,
                ("command", e.origin(), &e.name),
                "Копировать команду",
                || e.command.clone(),
            );
            crate::appearance::copy_button(
                ui,
                ("summary", e.origin(), &e.name),
                "Копировать сведения",
                || e.summary(),
            );
            if let Some(p) = e.item_path() {
                let ok = e.target.present != Some(false) && self.busy.is_none();
                if ui
                    .add_enabled(ok, egui::Button::new(tr("В проводнике")))
                    .clicked()
                {
                    self.file_command = Some(FileCommand::Reveal(p.into()));
                }
                if ui
                    .add_enabled(ok, egui::Button::new(tr("Свойства файла")))
                    .clicked()
                {
                    self.file_command = Some(FileCommand::Properties(p.into()));
                }
            }
            if let Some(link) = e.shortcut_path()
                && Some(link) != e.target.file.as_deref()
                && ui.button(tr("Показать сам ярлык")).clicked()
            {
                self.file_command = Some(FileCommand::Reveal(link.into()));
            }
        });
        egui::CollapsingHeader::new(tr("Где зарегистрировано"))
            .id_salt(("startup-location", e.origin(), &e.name))
            .show(ui, |ui| {
                let source = e.registration();
                ui.add(
                    egui::Label::new(RichText::new(&source).monospace())
                        .wrap()
                        .selectable(true),
                );
                crate::appearance::copy_button(
                    ui,
                    "registration",
                    tr("Копировать регистрацию"),
                    || source,
                );
            });
        ui.add_space(6.);
        ui.label(RichText::new("Работающие процессы").strong());
        if !e.target.can_match_process() {
            ui.weak(tr(
                "Для этой команды нельзя однозначно определить приложение по пути.",
            ));
            return;
        }
        let mut hits: Vec<_> = records
            .iter()
            .filter(|r| {
                r.key.created_at.is_some()
                    && r.path
                        .as_deref()
                        .is_some_and(|path| e.target.matches_process(path))
            })
            .collect();
        hits.sort_unstable_by_key(|r| r.key.pid);
        if hits.is_empty() {
            ui.weak(tr("Нет подтверждённых совпадений по пути приложения."));
            return;
        }
        self.chosen_pid = self
            .chosen_pid
            .filter(|k| hits.iter().any(|r| r.key == *k))
            .or_else(|| (hits.len() == 1).then_some(hits[0].key));
        if hits.len() == 1 {
            ui.label(format!("{} · PID {}", hits[0].name, hits[0].key.pid));
        } else {
            egui::ComboBox::from_id_salt("startup-process")
                .selected_text(self.chosen_pid.map_or_else(
                    || fmt_tr("Выберите процесс ({0})", &[hits.len().to_string()]),
                    |k| format!("PID {}", k.pid),
                ))
                .show_ui(ui, |ui| {
                    for r in hits {
                        ui.selectable_value(
                            &mut self.chosen_pid,
                            Some(r.key),
                            format!("{} · PID {}", r.name, r.key.pid),
                        );
                    }
                });
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    self.chosen_pid.is_some(),
                    egui::Button::new(tr("К процессу")),
                )
                .clicked()
            {
                self.go_to_process = self.chosen_pid;
            }
            if ui
                .add_enabled(
                    self.busy.is_none()
                        && records.iter().any(|r| {
                            Some(r.key) == self.chosen_pid
                                && !r.observed_only
                                && r.key.pid > 4
                                && r.key.pid != std::process::id()
                        }),
                    egui::Button::new(tr("Снять задачу…")),
                )
                .on_hover_text(
                    "Завершить только выбранный PID сейчас. Правило запуска при входе не меняется.",
                )
                .clicked()
            {
                self.end_process = self.chosen_pid;
            }
        });
    }
}
