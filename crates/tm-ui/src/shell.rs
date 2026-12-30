mod analytics;
mod header;
mod icons;
mod library;
mod palette;
mod preferences;
mod process;
mod query;
mod resources;
mod workspace;
pub use palette::Destination;
pub use preferences::ShellPreferences;
pub use resources::Totals;
mod rows;

use eframe::egui::{self, *};
use icons::Icons;
use rows::TableState;
pub(crate) use rows::priority as priority_name;
#[cfg(test)]
pub(crate) use rows::tests::record as test_record;
use tm_core::ProcessKey;
use tm_windows::details::Record;
use tm_windows::i18n::tr;

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
#[repr(u8)]
pub enum Page {
    #[default]
    Processes = 0,
    Performance = 1,
    History = 2,
    Startup = 3,
    Users = 4,
    Details = 5,
    Services = 6,
    Settings = 7,
    Snapshots = 8,
}

impl Page {
    // Visual order. Discriminants are persisted in settings.json and map to Alt+1…9.
    pub const ALL: [Self; 9] = [
        Self::Processes,
        Self::Performance,
        Self::History,
        Self::Startup,
        Self::Users,
        Self::Details,
        Self::Services,
        Self::Snapshots,
        Self::Settings,
    ];
    pub fn from_slot(slot: usize) -> Option<Self> {
        Self::ALL.into_iter().find(|p| *p as usize == slot)
    }
    pub fn title(self) -> &'static str {
        let text = match self {
            Self::Processes => "Процессы",
            Self::Performance => "Производительность",
            Self::History => "Журнал приложений",
            Self::Startup => "Автозагрузка приложений",
            Self::Users => "Пользователи",
            Self::Details => "Сведения",
            Self::Services => "Службы",
            Self::Settings => "Параметры",
            Self::Snapshots => "Снимки процессов",
        };
        tr(text)
    }
    fn symbol(self) -> char {
        match self {
            Self::Processes => '\u{ECAA}',
            Self::Performance => '\u{E9D9}',
            Self::History => '\u{E81C}',
            Self::Startup => '\u{EC4A}',
            Self::Users => '\u{E716}',
            Self::Details => '\u{E8FD}',
            Self::Services => '\u{EA86}',
            Self::Settings => '\u{E713}',
            Self::Snapshots => '\u{E8B9}',
        }
    }
}

#[derive(Clone, Debug)]
pub enum Action {
    Run,
    End(ProcessKey),
    EndTree(ProcessKey),
    Efficiency(ProcessKey, bool),
    Priority(ProcessKey, u32),
    Affinity(ProcessKey),
    GpuPreference(ProcessKey),
    Threads(ProcessKey),
    Virtualization(ProcessKey, bool),
    Location(ProcessKey),
    Properties(ProcessKey),
    SwitchTo(ProcessKey),
    GoServices(ProcessKey),
    Copy(String),
    Refresh,
    ToggleUpdates,
    Hardware(String, Destination),
    Snapshots,
    Analyze(ProcessKey),
    SearchOnline(ProcessKey),
    OpenNative,
}

pub struct Shell {
    pub page: Page,
    pub query: String,
    queries: [String; Page::ALL.len()],
    back: Vec<Page>,
    forward: Vec<Page>,
    prior_work: Option<Page>,
    help_open: bool,
    palette: palette::Commands,
    library: library::Library,
    pub waiting: bool,
    pub paused: bool,
    pub process_error: Option<String>,
    pub notice: Option<String>,
    pub pressure: Option<&'static str>,
    pub ready_update: Option<semver::Version>,
    pub install_update_on_close: bool,
    navigation_open: Option<bool>,
    processes: TableState,
    details: TableState,
    selected: Option<ProcessKey>,
    icons: Icons,
}

impl Default for Shell {
    fn default() -> Self {
        Self {
            page: Page::Processes,
            query: String::new(),
            queries: Default::default(),
            back: Vec::new(),
            forward: Vec::new(),
            prior_work: None,
            help_open: false,
            palette: Default::default(),
            library: Default::default(),
            waiting: false,
            paused: false,
            process_error: None,
            notice: None,
            pressure: None,
            ready_update: None,
            install_update_on_close: false,
            navigation_open: None,
            processes: TableState::new(false),
            details: TableState::new(true),
            selected: None,
            icons: Icons::default(),
        }
    }
}

use tm_fluent::{Palette as Colors, fitted_text};

fn section_title(ui: &Ui, text: &str) -> RichText {
    crate::appearance::section(ui, text, 17.)
}

fn glyph(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("icons".into()))
}

fn icon_button(ui: &mut Ui, symbol: char, name: &str, size: Vec2) -> Response {
    let resp = tm_fluent::toolbar_button(ui, symbol, name, false, size);
    resp.on_hover_text(name)
}

fn consume(ctx: &Context, mods: Modifiers, key: Key) -> bool {
    ctx.input_mut(|i| i.consume_key(mods, key))
}

fn feedback_banner(
    ctx: &Context,
    tone: tm_fluent::Tone,
    title: &str,
    message: &str,
    copy_label: &'static str,
    dismiss_label: &str,
) -> bool {
    TopBottomPanel::bottom("system-feedback")
        .show(ctx, |ui| {
            tm_fluent::notice(ui, tone, title, "", |ui| {
                ScrollArea::vertical()
                    .max_height(52.)
                    .show(ui, |ui| ui.add(Label::new(message).wrap().selectable(true)));
                ui.horizontal_wrapped(|ui| {
                    crate::appearance::copy_button(ui, copy_label, copy_label, || {
                        message.to_owned()
                    });
                    ui.small_button(dismiss_label).clicked()
                })
                .inner
            })
        })
        .inner
}

impl Shell {
    fn preferred_sidebar(&self, width: f32) -> f32 {
        (width
            - if matches!(self.page, Page::Processes | Page::Details) {
                615.
            } else {
                395.
            })
        .clamp(50., 240.)
    }
    pub fn navigate(&mut self, page: Page) {
        if self.page != page {
            if self.back.len() >= 64 {
                self.back.remove(0);
            }
            self.back.push(self.page);
            self.forward.clear();
            self.visit(page);
        }
    }
    fn visit(&mut self, page: Page) {
        if self.page != Page::Settings {
            self.prior_work = Some(self.page);
        }
        self.queries[self.page as usize] = std::mem::take(&mut self.query);
        self.query = std::mem::take(&mut self.queries[page as usize]);
        self.page = page;
    }
    pub fn working_page(&self) -> Option<Page> {
        if self.page == Page::Settings {
            self.prior_work
        } else {
            Some(self.page)
        }
    }
    fn retrace(&mut self, forward: bool) {
        if let Some(next) = if forward {
            self.forward.pop()
        } else {
            self.back.pop()
        } {
            if forward {
                self.back.push(self.page)
            } else {
                self.forward.push(self.page)
            }
            self.visit(next);
        }
    }
    pub fn select_process(&mut self, key: ProcessKey) {
        self.navigate(Page::Details);
        self.selected = Some(key);
        self.query.clear();
        self.details.only_pins(false);
        self.details.set_filter(rows::QuickFilter::All);
        self.details.set_branch(None);
        self.details.scroll_selected = true;
    }

    /// Advance snapshot whenever records are replaced, reordered or edited, including clears.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        records: &[Record],
        snapshot: u64,
        totals: Totals,
        content: impl FnOnce(Page, &mut Ui, &mut String),
    ) -> Vec<Action> {
        let colors = Colors::get(ctx);
        self.icons.collect(ctx);
        let mut actions = Vec::new();
        let shortcuts = !self.help_open
            && !self.palette.is_open()
            && !self.library.open
            && !ctx.memory(|m| m.top_modal_layer().is_some())
            && !Popup::is_any_open(ctx);
        if shortcuts && consume(ctx, Modifiers::CTRL, Key::K) {
            self.palette.open(ctx, records);
        }
        if shortcuts
            && matches!(self.page, Page::Processes | Page::Details)
            && consume(ctx, Modifiers::CTRL | Modifiers::SHIFT, Key::F)
        {
            self.library.begin(ctx);
        }
        let shortcuts = shortcuts && !self.palette.is_open() && !self.library.open;
        if shortcuts {
            if consume(ctx, Modifiers::CTRL, Key::Comma) {
                self.navigate(Page::Settings);
            }
            if consume(ctx, Modifiers::ALT, Key::ArrowLeft)
                || ctx.input(|i| i.pointer.button_clicked(PointerButton::Extra1))
            {
                self.retrace(false);
            }
            if consume(ctx, Modifiers::ALT, Key::ArrowRight)
                || ctx.input(|i| i.pointer.button_clicked(PointerButton::Extra2))
            {
                self.retrace(true);
            }
            if consume(ctx, Modifiers::NONE, Key::F1) {
                self.help_open = true;
            }
            let numbers = [
                Key::Num1,
                Key::Num2,
                Key::Num3,
                Key::Num4,
                Key::Num5,
                Key::Num6,
                Key::Num7,
                Key::Num8,
                Key::Num9,
            ];
            for page in Page::ALL {
                if consume(ctx, Modifiers::ALT, numbers[page as usize]) {
                    self.navigate(page);
                }
            }
        }
        if shortcuts && consume(ctx, Modifiers::ALT, Key::N) {
            actions.push(Action::Run);
        }
        if shortcuts && consume(ctx, Modifiers::NONE, Key::F5) {
            actions.push(Action::Refresh);
        }
        // The rounded content surface sits on continuous window chrome. Filling only
        // the two adjacent panels would leave the antialiased corner over the clear color.
        ctx.layer_painter(LayerId::background())
            .rect_filled(ctx.screen_rect(), 0, colors.chrome);
        if let Some(error) = &self.notice {
            if feedback_banner(
                ctx,
                tm_fluent::Tone::Error,
                "Сообщение диспетчера задач",
                error,
                "Копировать ошибку",
                "Закрыть",
            ) {
                self.notice = None;
            }
        } else if let Some(reason) = self.pressure {
            egui::TopBottomPanel::top("memory-pressure").show(ctx, |ui| {
                if tm_fluent::notice(
                    ui,
                    tm_fluent::Tone::Warning,
                    "Нехватка памяти",
                    reason,
                    |ui| ui.button("Показать причины").clicked(),
                ) {
                    actions.push(Action::Hardware("ram".into(), Destination::Diagnosis));
                }
            });
        } else if let Some(version) = &self.ready_update {
            let (tone, title, next) = if self.install_update_on_close {
                (
                    tm_fluent::Tone::Warning,
                    "Обновление при выходе",
                    "Установка начнётся, когда вы закроете TM.",
                )
            } else {
                (
                    tm_fluent::Tone::Info,
                    "Обновление готово",
                    "Начать установку можно в параметрах.",
                )
            };
            let message = format!("TM {version} скачан и проверен. {next}");
            if feedback_banner(
                ctx,
                tone,
                title,
                &message,
                "Копировать сообщение",
                "Понятно",
            ) {
                self.ready_update = None;
            }
        }
        self.show_header(ctx, &colors, &mut actions, records);
        let palette_frame = self.palette.is_open() || self.library.open;
        if let Some(query) = self.library.show(ctx, &self.query) {
            self.query = query;
            let t = if self.page == Page::Details {
                &mut self.details
            } else {
                &mut self.processes
            };
            t.only_pins(false);
            t.set_filter(rows::QuickFilter::All);
        }
        if palette_frame && let Some(cmd) = self.palette.show(ctx, self.paused) {
            match cmd {
                palette::Command::Page(p) => self.navigate(p),
                palette::Command::Refresh => actions.push(Action::Refresh),
                palette::Command::Pause => actions.push(Action::ToggleUpdates),
                palette::Command::Run => actions.push(Action::Run),
                palette::Command::Help => self.help_open = true,
                palette::Command::Device(key, d) => actions.push(Action::Hardware(key, d)),
                palette::Command::Process(key) => {
                    if self.process_error.is_none() && records.iter().any(|r| r.key == key) {
                        self.select_process(key);
                    } else {
                        self.notice = Some(format!(
                            "Не удалось открыть процесс с PID {}: этого экземпляра нет в текущем снимке.",
                            key.pid
                        ));
                    }
                }
            }
        }
        if self.paused && self.page != Page::Settings {
            TopBottomPanel::top("collection-paused")
                .show_separator_line(false)
                .frame(Frame::new().inner_margin(Margin::symmetric(8, 4)))
                .show(ctx, |ui| {
                    let palette = tm_fluent::Palette::get(ui.ctx());
                    let warn = if palette.contrast {
                        palette.ink
                    } else {
                        ui.visuals().warn_fg_color
                    };
                    let fill = if palette.contrast {
                        palette.surface
                    } else {
                        palette.surface.lerp_to_gamma(warn, 0.08)
                    };
                    let resp = Frame::new()
                        .fill(fill)
                        .stroke(Stroke::new(1.0_f32, palette.border))
                        .corner_radius(6.0)
                        .inner_margin(Margin::symmetric(12, 6))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if tm_fluent::accent_button(ui, tr("Возобновить"), true).clicked()
                                {
                                    actions.push(Action::ToggleUpdates);
                                }
                                if ui.button(tr("Обновить (F5)")).clicked() {
                                    actions.push(Action::Refresh);
                                }
                                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                    ui.add_space(4.0);
                                    ui.strong(tr("Автообновление приостановлено"));
                                    ui.weak("·");
                                    ui.add(
                                        Label::new(
                                            RichText::new(tr(
                                                "Данные не обновляются автоматически.",
                                            ))
                                            .weak(),
                                        )
                                        .truncate(),
                                    );
                                });
                            });
                        });
                    let bar = Rect::from_min_size(
                        pos2(resp.response.rect.left(), resp.response.rect.top() + 5.0),
                        vec2(3.0, (resp.response.rect.height() - 10.0).max(8.0)),
                    );
                    ui.painter().rect_filled(bar, 1.5, warn);
                });
        }
        if self.help_open {
            self.show_help(ctx);
        }
        let expanded = self
            .navigation_open
            .unwrap_or(ctx.screen_rect().width() >= 900.0);
        let width = if expanded {
            self.preferred_sidebar(ctx.screen_rect().width())
        } else {
            50.0
        };
        let expanded = expanded && width >= 150.;
        let width = if expanded { width } else { 50. };
        SidePanel::left("task-manager-navigation")
            .show_separator_line(false)
            .resizable(false)
            .exact_width(width)
            .frame(Frame::new().inner_margin(Margin::symmetric(4, 4)))
            .show(ctx, |ui| {
                ui.visuals_mut().override_text_color = (!colors.contrast).then_some(colors.text());
                ui.spacing_mut().item_spacing.y = 4.0;
                if ui.available_height() < Page::ALL.len() as f32 * 40. + 4. {
                    ScrollArea::vertical()
                        .id_salt("navigation-short-window")
                        .show(ui, |ui| {
                            for page in Page::ALL {
                                self.nav_row(ui, page, expanded, &colors);
                            }
                        });
                    return;
                }
                for page in Page::ALL.into_iter().filter(|p| *p != Page::Settings) {
                    self.nav_row(ui, page, expanded, &colors);
                }
                ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                    self.nav_row(ui, Page::Settings, expanded, &colors);
                    if expanded && ui.available_height() >= 112. {
                        ui.add_space(4.);
                        ui.vertical(|ui| {
                            ui.separator();
                            ui.small(if self.paused {
                                "Система · пауза"
                            } else {
                                "Система"
                            });
                            use tm_windows::performance::Kind;
                            for (kind, label, value) in [
                                (Kind::Cpu, "ЦП", totals.cpu),
                                (Kind::Memory, "Память", totals.memory),
                            ] {
                                let key = self.palette.device_key(kind);
                                if tm_fluent::meter_link(ui, label, value, key.is_some()).clicked()
                                    && let Some(key) = key
                                {
                                    actions
                                        .push(Action::Hardware(key.into(), Destination::Overview));
                                }
                            }
                        });
                    }
                });
            });

        let pixel = 1.0 / ctx.pixels_per_point();
        let mut surface = ctx.available_rect();
        surface.min = egui::pos2(
            (surface.min.x / pixel).round() * pixel,
            (surface.min.y / pixel).round() * pixel,
        );
        // DWM owns the client window's outer right and bottom edges. Clip the
        // surface there so only its inner top/left boundary is visible.
        surface.max += Vec2::splat(2.0 * pixel);
        ctx.layer_painter(LayerId::background()).rect(
            surface,
            CornerRadius {
                nw: 8,
                ne: 0,
                sw: 0,
                se: 0,
            },
            colors.surface,
            Stroke::new(pixel, colors.border),
            StrokeKind::Inside,
        );
        CentralPanel::default()
            .frame(Frame::NONE)
            .show(ctx, |outer| {
                let rect =
                    Rect::from_min_max(surface.min + Vec2::splat(pixel), outer.max_rect().max);
                outer.scope_builder(UiBuilder::new().max_rect(rect), |ui| {
                    if palette_frame {
                        ui.disable();
                    }
                    ui.set_clip_rect(ui.clip_rect().intersect(rect));
                    ui.visuals_mut().override_text_color =
                        (!colors.contrast).then_some(colors.text());
                    ui.visuals_mut().widgets.hovered.weak_bg_fill = colors.hover;
                    ui.visuals_mut().extreme_bg_color = colors.surface;
                    ui.visuals_mut().selection.bg_fill = colors.selected;
                    if matches!(self.page, Page::Processes | Page::Details) {
                        let details = self.page == Page::Details;
                        let table = if details {
                            &mut self.details
                        } else {
                            &mut self.processes
                        };
                        let jump = process::show(
                            ui,
                            records,
                            snapshot,
                            &mut self.query,
                            self.waiting,
                            self.process_error.as_deref(),
                            details,
                            totals,
                            table,
                            &mut self.selected,
                            &mut self.icons,
                            &mut actions,
                            &colors,
                        );
                        match jump {
                            Some(process::Jump::Details(key)) => self.select_process(key),
                            Some(process::Jump::Branch(key)) => {
                                if let Some(root) = records.iter().find(|r| r.key == key) {
                                    self.select_process(key);
                                    self.details.set_branch(Some(root));
                                    ctx.memory_mut(|m| {
                                        m.request_focus(Id::new(("tm-process-rows-focus", true)))
                                    });
                                }
                            }
                            None => {}
                        }
                    } else {
                        let spacing = ui.spacing().item_spacing.y;
                        ui.spacing_mut().item_spacing.y = 0.0;
                        let toolbar = ui.allocate_ui_with_layout(
                            vec2(ui.available_width(), 49.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.add_space(16.0);
                                ui.add(Label::new(section_title(ui, self.page.title())).truncate());
                                if !matches!(self.page, Page::Settings | Page::Snapshots) {
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        ui.add_space(8.0);
                                        if icon_button(
                                            ui,
                                            '\u{E710}',
                                            "Запустить новую задачу (Alt+N)",
                                            vec2(36.0, 32.0),
                                        )
                                        .clicked()
                                        {
                                            actions.push(Action::Run);
                                        }
                                    });
                                }
                            },
                        );
                        toolbar_border(ui, toolbar.response.rect, colors.border);
                        ui.spacing_mut().item_spacing.y = spacing;
                        if self.page == Page::Performance {
                            // The resource-list splitter begins directly at the command bar.
                            content(self.page, ui, &mut self.query);
                        } else {
                            Frame::new()
                                .inner_margin(Margin::symmetric(14, 9))
                                .show(ui, |ui| content(self.page, ui, &mut self.query));
                        }
                    }
                });
            });
        actions
    }
    fn nav_row(&mut self, ui: &mut Ui, page: Page, expanded: bool, colors: &Colors) {
        let r = nav_item(ui, page, self.page, expanded, colors);
        if r.clicked() {
            self.navigate(page);
            return;
        }
        if r.has_focus()
            && !self.palette.is_open()
            && !Popup::is_any_open(ui.ctx())
            && ui.memory(|m| m.is_above_modal_layer(ui.layer_id()))
        {
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(
                    r.id,
                    egui::EventFilter {
                        vertical_arrows: true,
                        ..Default::default()
                    },
                )
            });
            let index = Page::ALL.iter().position(|p| *p == page).unwrap();
            let last = Page::ALL.len() - 1;
            let n = ui.input_mut(|i| {
                if i.consume_key(Modifiers::NONE, Key::ArrowDown) {
                    Some((index + 1).min(last))
                } else if i.consume_key(Modifiers::NONE, Key::ArrowUp) {
                    Some(index.saturating_sub(1))
                } else if i.consume_key(Modifiers::NONE, Key::Home) {
                    Some(0)
                } else if i.consume_key(Modifiers::NONE, Key::End) {
                    Some(last)
                } else {
                    None
                }
            });
            if let Some(n) = n {
                let p = Page::ALL[n];
                self.navigate(p);
                ui.memory_mut(|m| m.request_focus(Id::new(("tm-nav", p))));
            }
            if r.gained_focus() {
                r.scroll_to_me(None);
            }
        }
    }
}

fn toolbar_border(ui: &Ui, rect: Rect, color: Color32) {
    let scale = ui.ctx().pixels_per_point();
    let bottom = (rect.bottom() * scale).round() / scale;
    ui.painter().rect_filled(
        Rect::from_min_max(
            pos2(rect.left(), bottom - 1.0 / scale),
            pos2(rect.right(), bottom),
        ),
        0,
        color,
    );
}

fn nav_item(ui: &mut Ui, page: Page, current: Page, expanded: bool, colors: &Colors) -> Response {
    let (_, rect) = ui.allocate_space(vec2(ui.available_width(), 36.0));
    let response = ui.interact(rect, Id::new(("tm-nav", page)), Sense::click());
    let active = page == current;
    response.widget_info(|| {
        WidgetInfo::selected(WidgetType::SelectableLabel, true, active, page.title())
    });
    if active || response.hovered() || response.has_focus() {
        ui.painter().rect_filled(
            rect,
            5,
            if active {
                colors.selected
            } else {
                colors.hover
            },
        );
    }
    if active {
        ui.painter().rect_filled(
            Rect::from_center_size(pos2(rect.left() + 2.5, rect.center().y), vec2(3.0, 15.0)),
            2,
            if colors.contrast {
                colors.on_selected
            } else {
                colors.accent
            },
        );
    }
    let color = if active {
        colors.on_selected
    } else if response.hovered() || response.has_focus() {
        colors.on_control
    } else {
        colors.ink
    };
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect.shrink(1.),
            5,
            if colors.contrast {
                Stroke::new(2.0_f32, color)
            } else {
                ui.visuals().selection.stroke
            },
            StrokeKind::Inside,
        );
    }
    ui.painter().text(
        pos2(rect.left() + 21.0, rect.center().y),
        Align2::CENTER_CENTER,
        page.symbol(),
        glyph(16.0),
        color,
    );
    if expanded {
        fitted_text(
            ui,
            page.title(),
            TextStyle::Body.resolve(ui.style()),
            color,
            Rect::from_min_max(
                pos2(rect.left() + 44.0, rect.top()),
                pos2(rect.right() - 6.0, rect.bottom()),
            ),
            Align2::LEFT_CENTER,
        );
    }
    response.on_hover_text(format!("{} (Alt+{})", page.title(), page as usize + 1))
}

#[cfg(test)]
mod tests;
