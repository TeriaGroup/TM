use super::{Action, Colors, Page, Shell, consume, glyph, icon_button, rows::QuickFilter};
use eframe::egui::*;
use tm_windows::i18n::tr;

impl Shell {
    fn nav_toggle(&mut self, ui: &mut Ui) {
        let button = icon_button(
            ui,
            '\u{E700}',
            "Развернуть или свернуть область навигации",
            vec2(40.0, 34.0),
        );
        if self.preferred_sidebar(ui.ctx().screen_rect().width()) < 150. {
            Popup::menu(&button).show(|ui| {
                ScrollArea::vertical()
                    .max_height((ui.ctx().screen_rect().height() - 40.).max(60.))
                    .show(ui, |ui| {
                        for p in Page::ALL {
                            if ui.selectable_label(self.page == p, p.title()).clicked() {
                                self.navigate(p);
                                ui.close();
                            }
                        }
                    })
            });
        } else if button.clicked() {
            self.navigation_open = Some(
                !self
                    .navigation_open
                    .unwrap_or(ui.ctx().screen_rect().width() >= 900.0),
            );
        }
    }

    pub(super) fn show_header(
        &mut self,
        ctx: &Context,
        colors: &Colors,
        actions: &mut Vec<Action>,
        records: &[tm_windows::details::Record],
    ) {
        let modal = self.help_open
            || self.library.open
            || self.palette.is_open()
            || ctx.memory(|m| m.top_modal_layer().is_some())
            || Popup::is_any_open(ctx);
        let search_requested = !modal
            && (consume(ctx, Modifiers::CTRL, Key::F) || consume(ctx, Modifiers::ALT, Key::F));
        let search_id = Id::new("task-manager-search-input");
        if !modal
            && (!self.query.is_empty() || ctx.memory(|m| m.has_focus(search_id)))
            && consume(ctx, Modifiers::NONE, Key::Escape)
        {
            self.query.clear();
            ctx.memory_mut(|m| m.surrender_focus(search_id));
        }
        TopBottomPanel::top("task-manager-search")
            .show_separator_line(false)
            .exact_height(52.0)
            .frame(Frame::new().inner_margin(Margin::symmetric(8, 5)))
            .show(ctx, |ui| {
                if self.palette.is_open() || self.help_open || self.library.open {
                    ui.disable();
                }
                ui.visuals_mut().override_text_color = (!colors.contrast).then_some(colors.text());
                ui.horizontal_centered(|ui| {
                    self.nav_toggle(ui);
                    ui.spacing_mut().item_spacing.x = 4.;
                    for (forward, symbol, label, destination) in [
                        (
                            false,
                            '\u{E72B}',
                            "Назад (Alt+←)",
                            self.back.last().copied(),
                        ),
                        (
                            true,
                            '\u{E72A}',
                            "Вперёд (Alt+→)",
                            self.forward.last().copied(),
                        ),
                    ] {
                        let hint = destination.map_or_else(
                            || label.to_owned(),
                            |p| format!("{label}: {}", p.title()),
                        );
                        if ui
                            .add_enabled_ui(destination.is_some(), |ui| {
                                icon_button(ui, symbol, &hint, vec2(30., 32.))
                            })
                            .inner
                            .clicked()
                        {
                            self.retrace(forward);
                        }
                    }
                    let wide = ctx.screen_rect().width() >= 800.;
                    let right_controls = if wide { 180. } else { 79. };
                    let right = ui.max_rect().right();
                    let left = ui.next_widget_position().x;
                    let width = (ctx.screen_rect().width() * 0.39)
                        .clamp(180.0, 510.0)
                        .min((right - left - right_controls).max(1.0));
                    let x = (ctx.screen_rect().center().x - width / 2.0)
                        .clamp(left, (right - right_controls - width).max(left));
                    ui.add_space((x - left).max(0.0));
                    let response = Frame::new()
                        .fill(colors.control)
                        .stroke(Stroke::new(1.0_f32, colors.border))
                        .corner_radius(5)
                        .inner_margin(Margin::symmetric(9, 3))
                        .show(ui, |ui| {
                            self.search_box(ui, width, search_id, search_requested, colors)
                        })
                        .response;
                    if ui.memory(|m| m.has_focus(search_id)) {
                        let rect = response.rect.shrink(1.5);
                        ui.painter().hline(
                            rect.x_range(),
                            rect.bottom(),
                            Stroke::new(
                                2.0_f32,
                                if colors.contrast {
                                    colors.on_control
                                } else {
                                    colors.accent
                                },
                            ),
                        );
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let (icon, hint) = if self.paused {
                            ('\u{E768}', "Возобновить автообновление")
                        } else {
                            ('\u{E769}', "Приостановить автообновление")
                        };
                        if icon_button(ui, icon, hint, vec2(32., 32.)).clicked() {
                            actions.push(Action::ToggleUpdates);
                        }
                        let r = if wide {
                            ui.add(
                                Button::new(tr("Команды"))
                                    .shortcut_text("Ctrl+K")
                                    .min_size(vec2(104., 32.)),
                            )
                            .on_hover_text("Найти команду, устройство или процесс (Ctrl+K)")
                        } else {
                            icon_button(
                                ui,
                                '\u{E756}',
                                "Найти команду, устройство или процесс (Ctrl+K)",
                                vec2(32., 32.),
                            )
                        };
                        if r.clicked() {
                            self.palette.open(ctx, records);
                        }
                    });
                });
            });
    }

    pub(super) fn show_help(&mut self, ctx: &Context) {
        let modal=Modal::new(Id::new("tm-keyboard-help")).show(ctx,|ui|{
            ui.set_width((ctx.screen_rect().width()-48.).clamp(1.,530.));
            ui.heading(tr("Справка"));
            ScrollArea::vertical().id_salt("tm-help-body").max_height((ctx.screen_rect().height()-115.).max(40.)).show(ui,|ui|{
                ui.strong(tr("Клавиатура"));
                for (keys,line) in [("Ctrl+K","Найти команду, устройство или процесс по имени и PID"),("Ctrl+F","Поиск на текущей странице"),("Ctrl+,","Открыть параметры"),("Alt+1…8","Прежние разделы диспетчера"),("Alt+9","Снимки процессов: зафиксировать A и сравнить с B"),("Alt+← / →","Назад или вперёд"),("F5","Получить свежий снимок, в том числе на паузе"),("Esc","Закрыть диалог или очистить поиск"),("↑ / ↓","Выбор строки; Home / End — начало и конец"),("Enter","Ресурсы выбранного процесса"),("Ctrl+D / Ctrl+C","Закладка / копировать строку")]{ui.horizontal_wrapped(|ui|{tm_fluent::keycap(ui,keys);ui.label(line);});}
                ui.horizontal_wrapped(|ui|{tm_fluent::keycap(ui,"Ctrl+T");ui.label(tr("Показать выбранный процесс и всех его потомков в «Сведениях»"));});
                ui.label(tr("На границе столбца: ← / → меняют ширину; двойной щелчок подбирает её по содержимому."));
                ui.separator();
                ui.strong(tr("Поиск в процессах и подробностях"));
                ui.label(tr("Ctrl+Shift+F — сценарии диагностики, сохранённые запросы и справочник полей."));
                ui.label(tr("Ctrl+Shift+G — сводка по всем экземплярам в текущей выборке."));
                ui.label(tr("Слова сочетаются через пробел. Кавычки сохраняют фразу, минус исключает совпадение."));
                ui.monospace(r#"name:"Steam Client" -name:helper"#);
                ui.label(tr("pid:, parent: и session: — точное число. name:, path:, user:, publisher: и engine: — часть текста."));
                ui.label(tr("type:app, type:background, type:windows; state:eco и state:readonly."));
                ui.label(tr("Пороги: cpu>5 и gpu<80 — проценты; ram>512 — МиБ; disk>1 и net>1 — МиБ/с. Нет замера — нет совпадения."));
            });
            ui.button("Закрыть").clicked()
        });
        if modal.inner || modal.should_close() {
            self.help_open = false;
        }
    }

    fn search_box(&mut self, ui: &mut Ui, width: f32, id: Id, focus: bool, colors: &Colors) {
        ui.set_width((width - 20.0).max(1.0));
        ui.set_height(25.0);
        ui.horizontal_centered(|ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(14., 18.), Sense::hover());
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                "\u{E721}",
                glyph(13.),
                colors.on_control,
            );
            let process = matches!(self.page, Page::Processes | Page::Details);
            let size = vec2(
                (ui.available_width()
                    - if self.query.is_empty() { 0.0 } else { 26.0 }
                    - if process { 30. } else { 0. })
                .max(1.0),
                24.0,
            );
            let long_hint = match self.page {
                Page::Processes | Page::Details => "Введите имя, издателя или PID для поиска",
                Page::Users => "Имя пользователя",
                Page::Services => "Поиск служб",
                Page::History => "Поиск приложений",
                Page::Startup => "Имя, издатель, путь или состояние",
                Page::Settings => "Найти параметр",
                Page::Performance => "Найти устройство по имени или модели",
                Page::Snapshots => "Найти процесс в сравнении по имени или PID",
            };
            // Single-line TextEdit clips hint text without an ellipsis. Choose a cue
            // that fits the actual edit width.
            let font = TextStyle::Body.resolve(ui.style());
            let fits = |hint: &str| {
                ui.painter()
                    .layout_no_wrap(
                        hint.to_owned(),
                        font.clone(),
                        ui.visuals().weak_text_color(),
                    )
                    .size()
                    .x
                    + 8.0
                    <= size.x
            };
            let hint = if fits(long_hint) {
                long_hint
            } else if matches!(self.page, Page::Details | Page::Processes)
                && fits("Имя, издатель или PID")
            {
                "Имя, издатель или PID"
            } else {
                "Поиск"
            };
            let edit = tm_fluent::search_field(ui, id, &mut self.query, long_hint, |ui, input| {
                ui.add_sized(
                    size,
                    input.frame(false).text_color(colors.on_control).hint_text(
                        RichText::new(hint).color(if colors.contrast {
                            colors.on_control
                        } else {
                            colors.muted
                        }),
                    ),
                )
            });
            let edit = if hint != long_hint {
                edit.on_hover_text(long_hint)
            } else {
                edit
            };
            if focus {
                edit.request_focus();
                if let Some(mut state) = TextEdit::load_state(ui.ctx(), id) {
                    state.cursor.set_char_range(Some(text::CCursorRange::two(
                        text::CCursor::new(0),
                        text::CCursor::new(self.query.chars().count()),
                    )));
                    state.store(ui.ctx(), id);
                }
            }
            if !self.query.is_empty()
                && icon_button(ui, '\u{E711}', "Очистить поиск", vec2(20.0, 20.0)).clicked()
            {
                self.query.clear();
                edit.request_focus();
            }
            if process {
                let state = if self.page == Page::Details {
                    &mut self.details
                } else {
                    &mut self.processes
                };
                let filter =
                    icon_button(ui, '\u{E71C}', "Быстрые фильтры процессов", vec2(24., 24.));
                if state.filter != QuickFilter::All {
                    ui.painter().circle_filled(
                        filter.rect.right_top() + vec2(-3., 3.),
                        2.5,
                        if colors.contrast {
                            colors.on_control
                        } else {
                            colors.accent
                        },
                    );
                }
                Popup::menu(&filter).show(|ui| {
                    if ui
                        .button("Библиотека запросов…")
                        .on_hover_text("Сценарии, мои запросы и поля (Ctrl+Shift+F)")
                        .clicked()
                    {
                        self.library.begin(ui.ctx());
                        ui.close();
                    }
                    ui.strong(tr("Быстрые фильтры"));
                    for f in QuickFilter::ALL {
                        if ui.selectable_label(f == state.filter, f.title()).clicked() {
                            state.set_filter(f);
                            ui.close();
                        }
                    }
                });
            }
        });
    }
}
