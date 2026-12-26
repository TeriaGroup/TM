use super::{
    Action, Colors, Page, consume, glyph,
    icons::Icons,
    rows::{Branch, Entry, Field, GROUP_NAMES, TableState, Usage, cell, priority},
};
use eframe::egui::*;
use egui_extras::{Column, TableBuilder};
use tm_core::ProcessKey;
use tm_windows::details::{Group, Record};
use tm_windows::i18n::{fmt_tr, tr};

pub(super) enum Jump {
    Details(ProcessKey),
    Branch(ProcessKey),
}

fn controllable(r: &Record) -> bool {
    !r.observed_only
        && r.key.created_at.is_some()
        && r.key.pid > 4
        && r.key.pid != std::process::id()
}

fn efficiency_target(r: &Record, count: usize) -> Option<(ProcessKey, bool)> {
    if count != 1 || !controllable(r) {
        return None;
    }
    Some((r.key, !r.efficiency?))
}

/// Two overlapping leaf outlines and their veins, in a 16 × 14 logical-pixel box.
/// The right edge follows the status column when the user resizes it.
fn efficiency_badge(ui: &mut Ui, cell: Rect, text: String, tooltip: &str, green: Color32) {
    let rect = Rect::from_min_size(
        pos2(cell.right() - 26.0, cell.center().y - 7.0),
        vec2(16.0, 14.0),
    );
    let origin = eframe::egui::emath::GuiRounding::round_to_pixels(
        rect.min,
        ui.painter().pixels_per_point(),
    );
    let color = green;
    let stroke = Stroke::new(1.0_f32, color);
    let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(cell));
    let path = |points: &[(f32, f32)]| {
        painter.add(Shape::line(
            points.iter().map(|&(x, y)| origin + vec2(x, y)).collect(),
            stroke,
        ));
    };
    path(&[
        (8.7, 2.7),
        (7.7, 1.4),
        (6.4, 0.65),
        (5.2, 0.5),
        (0.5, 0.5),
        (0.5, 5.5),
        (0.7, 7.1),
        (1.4, 8.4),
        (2.5, 9.3),
        (3.8, 9.7),
        (5.5, 9.7),
    ]);
    path(&[(3.4, 3.6), (5.9, 6.3)]);
    path(&[
        (6.7, 10.9),
        (5.8, 9.4),
        (5.55, 7.7),
        (5.8, 5.9),
        (6.7, 4.3),
        (8.0, 3.2),
        (9.8, 2.6),
        (11.0, 2.5),
        (15.5, 2.5),
        (15.5, 6.8),
        (15.25, 8.8),
        (14.5, 10.4),
        (13.3, 11.7),
        (11.8, 12.4),
        (10.1, 12.55),
        (8.4, 12.1),
        (6.7, 10.9),
    ]);
    path(&[(4.4, 13.5), (10.8, 6.9)]);
    let response = ui.allocate_rect(cell, Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Image, true, &text));
    response.on_hover_text(tooltip);
}

fn menu_item(ui: &mut Ui, label: &str, enabled: bool) -> bool {
    let clicked = ui.add_enabled(enabled, Button::new(label)).clicked();
    if clicked {
        ui.close();
    }
    clicked
}

/// Reserve the count before laying out the name: the bracketed suffix identifies a family.
fn family_name(ui: &mut Ui, name: &str, count: usize) {
    let bounds = ui.available_rect_before_wrap().shrink2(vec2(3., 0.));
    if !bounds.is_positive() {
        return;
    }
    let ink = ui.visuals().text_color();
    let muted = ui.visuals().weak_text_color();
    let font = TextStyle::Body.resolve(ui.style());
    let badge = ui.painter().layout_no_wrap(
        format!("({count})"),
        TextStyle::Small.resolve(ui.style()),
        muted,
    );
    let start = bounds.left();
    let end = (bounds.right() - badge.size().x - 4.).max(start);
    let text = Rect::from_min_max(bounds.min, pos2(end, bounds.bottom()));
    super::fitted_text(ui, name, font.clone(), ink, text, Align2::LEFT_CENTER);
    let x = (start
        + ui.painter()
            .layout_no_wrap(name.to_owned(), font, ink)
            .size()
            .x)
        .min(end)
        + 4.;
    ui.painter().with_clip_rect(bounds).galley(
        pos2(x, bounds.center().y - badge.size().y / 2.),
        badge,
        muted,
    );
    let target = ui.allocate_rect(bounds, Sense::hover());
    let title = format!("{name} · процессов: {count}");
    target.widget_info(|| WidgetInfo::labeled(WidgetType::Label, true, &title));
    target.on_hover_text(title);
}
fn numeric_cell(ui: &mut Ui, f: Field, value: &str, r: &Record, usage: &Usage) {
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.add_space(8.);
        ui.add(Label::new(value).truncate().sense(Sense::hover()))
            .on_hover_ui(|ui| {
                ui.label(format!("{}: {value}", f.title()));
                let help = match f {
                    Field::Disk | Field::DiskRead | Field::DiskWrite | Field::DiskIops => {
                        Some(usage.disk_note())
                    }
                    Field::Network if !r.activity.network_trace && usage.value(f).is_none() => {
                        Some("Трассировка сети для процессов недоступна; это не нулевой трафик.")
                    }
                    _ => f.help(),
                };
                if let Some(help) = help {
                    ui.label(help);
                }
                if usage.partial(f) && usage.value(f).is_some() {
                    ui.label(tr("* Есть замеры не для всей группы."));
                }
            });
    });
}

fn context(
    ui: &mut Ui,
    r: &Record,
    count: usize,
    details: bool,
    actions: &mut Vec<Action>,
    jump: &mut Option<Jump>,
    open_resources: &mut bool,
) {
    let key = r.key;
    let can = controllable(r);
    let identified = key.created_at.is_some();
    if menu_item(ui, "Ресурсы приложения…", identified) {
        *open_resources = true;
    }
    if !details && r.group == Group::App && menu_item(ui, "Переключиться", identified)
    {
        actions.push(Action::SwitchTo(key));
    }
    if menu_item(ui, "Завершить задачу", can) {
        actions.push(Action::End(key));
    }
    if menu_item(ui, "Завершить дерево процессов", can) {
        actions.push(Action::EndTree(key));
    }
    ui.separator();
    let eco = efficiency_target(r, count);
    if menu_item(
        ui,
        if eco.is_some_and(|(_, enable)| !enable) {
            "Отключить режим эффективности"
        } else {
            "Режим эффективности"
        },
        eco.is_some(),
    ) && let Some((key, enable)) = eco
    {
        actions.push(Action::Efficiency(key, enable));
    }
    if menu_item(ui, "Привязка к ядрам…", can && count == 1) {
        actions.push(Action::Affinity(key));
    }
    if menu_item(
        ui,
        "Предпочитаемый GPU…",
        identified && !r.observed_only && key.pid > 4 && count == 1,
    ) {
        actions.push(Action::GpuPreference(key));
    }
    if menu_item(
        ui,
        "Потоки процесса…",
        identified && !r.observed_only && count == 1 && key.pid != 0,
    ) {
        actions.push(Action::Threads(key));
    }
    if details {
        let enabled = r.extra.virtualization;
        if menu_item(
            ui,
            if enabled == Some(true) {
                "Отключить виртуализацию UAC"
            } else {
                "Включить виртуализацию UAC"
            },
            can && enabled.is_some(),
        ) {
            actions.push(Action::Virtualization(key, enabled != Some(true)));
        }
        ui.add_enabled_ui(can, |ui| {
            ui.menu_button("Задать приоритет", |ui| {
                for value in [0x100, 0x80, 0x8000, 0x20, 0x4000, 0x40] {
                    if ui
                        .selectable_label(r.priority == Some(value), priority(value))
                        .clicked()
                    {
                        actions.push(Action::Priority(key, value));
                        ui.close();
                    }
                }
            });
        });
        if menu_item(ui, "Анализ цепочки ожидания", identified) {
            actions.push(Action::Analyze(key));
        }
        if menu_item(ui, "Перейти к службам", identified && key.pid != 0) {
            actions.push(Action::GoServices(key));
        }
    } else if menu_item(ui, "Перейти к сведениям", true) {
        *jump = Some(Jump::Details(key));
    }
    ui.separator();
    if menu_item(
        ui,
        "Открыть расположение файла",
        identified && r.path.is_some(),
    ) {
        actions.push(Action::Location(key));
    }
    if menu_item(ui, "Поиск в Интернете", true) {
        actions.push(Action::SearchOnline(key));
    }
    if menu_item(ui, "Свойства", identified && r.path.is_some()) {
        actions.push(Action::Properties(key));
    }
    if menu_item(ui, "Копировать имя и PID", true) {
        actions.push(Action::Copy(format!("{}\t{}", r.name, key.pid)));
    }
}

fn column_menu(ui: &mut Ui, state: &mut TableState, details: bool) {
    ui.add(
        TextEdit::singleline(&mut state.column_search)
            .hint_text("Найти столбец")
            .desired_width(185.),
    );
    if ui
        .button("Добавить столбцы диска")
        .on_hover_text("Физическое чтение, запись и операции в секунду")
        .clicked()
    {
        for f in [Field::DiskRead, Field::DiskWrite, Field::DiskIops] {
            if !state.columns.contains(&f) {
                state.columns.push(f);
            }
        }
    }
    if ui
        .button("Добавить столбцы GPU")
        .on_hover_text("Загрузка, видеопамять, общая память и движок GPU")
        .clicked()
    {
        for f in [
            Field::Gpu,
            Field::GpuDedicated,
            Field::GpuShared,
            Field::GpuEngine,
        ] {
            if !state.columns.contains(&f) {
                state.columns.push(f);
            }
        }
    }
    ui.separator();
    let extra = if details {
        tm_windows::details::extra::Extra::COLUMNS.len()
    } else {
        0
    };
    let search = state.column_search.trim().to_lowercase();
    ScrollArea::vertical()
        .id_salt(("fields", details))
        .max_height((ui.ctx().screen_rect().height() - 148.0).clamp(45.0, 540.))
        .show(ui, |ui| {
            let mut n = 0;
            for field in Field::ALL.into_iter().chain((0..extra).map(Field::Extra)) {
                if !field.title().to_lowercase().contains(&search) {
                    continue;
                }
                n += 1;
                let mut checked = state.columns.contains(&field);
                if ui
                    .add_enabled(
                        field != Field::Name,
                        Checkbox::new(&mut checked, field.title()),
                    )
                    .changed()
                {
                    if checked {
                        state.columns.push(field);
                    } else {
                        super::workspace::hide(state, field);
                    }
                }
            }
            if n == 0 {
                ui.weak(tr("Столбцы не найдены."));
                if ui.small_button("Очистить поиск столбцов").clicked() {
                    state.column_search.clear();
                }
            }
        });
}

fn command(
    ui: &mut Ui,
    symbol: char,
    name: &str,
    shortcut: &str,
    wide: bool,
    enabled: bool,
) -> bool {
    let response = ui
        .add_enabled_ui(enabled, |ui| {
            tm_fluent::toolbar_button(ui, symbol, name, wide, vec2(30., 32.))
        })
        .inner;
    response
        .on_disabled_hover_text(fmt_tr(
            "{0}: выберите один процесс, для которого доступна эта команда.",
            &[name.to_string()],
        ))
        .on_hover_text(format!("{name} ({shortcut})"))
        .clicked()
}

#[allow(clippy::too_many_arguments)]
pub(super) fn show(
    ui: &mut Ui,
    records: &[Record],
    snapshot: u64,
    query: &mut String,
    waiting: bool,
    error: Option<&str>,
    details: bool,
    totals: super::Totals,
    state: &mut TableState,
    selected: &mut Option<ProcessKey>,
    icons: &mut Icons,
    actions: &mut Vec<Action>,
    colors: &Colors,
) -> Option<Jump> {
    let mut jump = None;
    let focus = Id::new(("tm-process-rows-focus", details));
    let unobstructed = ui.is_enabled()
        && !state.analysis.open
        && state.inspector.is_none()
        && !ui.memory(|m| m.has_focus(Id::new("task-manager-search-input")))
        && !Popup::is_any_open(ui.ctx())
        && ui.memory(|m| m.is_above_modal_layer(ui.layer_id()));
    let table_keys = unobstructed && ui.memory(|m| m.focused().is_none_or(|id| id == focus));
    let listing = state.listing(records, snapshot, query, details);
    let vram_comparison =
        (!details && !waiting && error.is_none() && state.columns.contains(&Field::GpuDedicated))
            .then(|| {
                let adapter = totals.header(Field::GpuDedicated).unwrap_or_default();
                fmt_tr(
                    "Видеопамять: на GPU {0} · по процессам {1}",
                    &[adapter, listing.process_vram_label()],
                )
            });
    let vram_tooltip = |ui: &mut Ui, comparison: &str| {
        ui.label(comparison);
        ui.label(fmt_tr("Есть показания у {0} из {1} процессов в списке. Фильтр меняет только сумму по процессам. * — данные неполные.", &[listing.vram_reported.to_string(), listing.matched.to_string()]));
        if let Some(help) = Field::GpuDedicated.help() {
            ui.label(help);
        }
    };
    if table_keys && consume(ui.ctx(), Modifiers::CTRL | Modifiers::SHIFT, Key::G) {
        state.analysis.open = true;
    }
    let table_keys = table_keys && !state.analysis.open;
    let unobstructed = unobstructed && !state.analysis.open;
    if let Some(group) = state.analysis.show(ui.ctx(), &listing, records) {
        *query = group;
    }
    let query_changed = state.top_on_query.as_deref() != Some(query.as_str());
    if query_changed {
        state.top_on_query = Some(query.clone());
    }
    let inspect = selected.filter(|k| k.created_at.is_some()).and_then(|k| {
        match listing.entries.get(listing.position(k)?)? {
            Entry::Process { usage, .. } => Some((k, usage.members > 1)),
            _ => None,
        }
    });
    if table_keys && inspect.is_some() && consume(ui.ctx(), Modifiers::NONE, Key::Enter) {
        state.inspector = inspect;
    }
    let branch_target = inspect
        .map(|(key, _)| key)
        .filter(|&key| Branch::available(key));
    if table_keys
        && let Some(key) = branch_target
        && consume(ui.ctx(), Modifiers::CTRL, Key::T)
    {
        jump = Some(Jump::Branch(key));
    }
    let filtered = !query.trim().is_empty()
        || state.pins_only
        || state.filter != super::rows::QuickFilter::All
        || state.branch.is_some();
    super::resources::inspector(
        ui,
        &mut state.inspector,
        &mut state.cpu_view,
        &listing,
        records,
        filtered,
    );
    {
        TopBottomPanel::bottom(Id::new(("process-count", details)))
            .resizable(false)
            .exact_height(35.0)
            .frame(Frame::new().fill(colors.surface))
            .show_inside(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.add_space(8.);
                    if ui
                        .add_enabled(inspect.is_some(), Button::new(tr("Ресурсы…")))
                        .on_hover_text("Ресурсы выбранной строки и видеокарты (Enter)")
                        .on_disabled_hover_text(
                            "Выберите процесс, для которого Windows сообщает время запуска.",
                        )
                        .clicked()
                    {
                        state.inspector = inspect;
                    }
                    if ui
                        .add_enabled(branch_target.is_some(), Button::new(tr("Ветка")))
                        .on_hover_text(
                            "Показать в «Сведениях» этот процесс и всех его потомков (Ctrl+T)",
                        )
                        .on_disabled_hover_text("Выберите процесс с известным временем запуска.")
                        .clicked()
                    {
                        jump = branch_target.map(Jump::Branch);
                    }
                    let msg = if error.is_some() {
                        "Нет снимка".into()
                    } else if waiting {
                        "Ожидание снимка".into()
                    } else if query.trim().is_empty()
                        && !state.pins_only
                        && state.filter == super::rows::QuickFilter::All
                    {
                        if state.branch.is_some() {
                            fmt_tr("В ветке: {0}", &[listing.matched.to_string()])
                        } else {
                            fmt_tr("Процессов: {0}", &[listing.matched.to_string()])
                        }
                    } else {
                        fmt_tr(
                            "Найдено: {0} из {1}",
                            &[listing.matched.to_string(), listing.total.to_string()],
                        )
                    };
                    ui.add(Label::new(RichText::new(&msg).weak()).truncate())
                        .on_hover_text(msg);
                    if state.pins_only && ui.small_button("Закладки ×").clicked() {
                        state.only_pins(false);
                    }
                    if state.filter != super::rows::QuickFilter::All
                        && ui
                            .small_button(format!("{} ×", state.filter.title()))
                            .on_hover_text("Снять быстрый фильтр, оставить текст поиска")
                            .clicked()
                    {
                        state.set_filter(super::rows::QuickFilter::All);
                    }
                    if let Some((k, _)) = inspect {
                        ui.add(
                            Label::new(RichText::new(format!("PID {}", k.pid)).small().weak())
                                .truncate(),
                        );
                    }
                    if let Some(comparison) = &vram_comparison {
                        ui.separator();
                        ui.add(Label::new(RichText::new(comparison).weak()).truncate())
                            .on_hover_ui(|ui| vram_tooltip(ui, comparison));
                    }
                });
            });
    }
    let mut selected_index = selected.and_then(|key| listing.position(key));
    if error.is_none()
        && selected.is_some()
        && selected_index.is_none()
        && !records.iter().any(|r| Some(r.key) == *selected)
    {
        *selected = None;
    }
    let active = selected_index.and_then(|i| match listing.entries[i] {
        Entry::Process { index, .. } => Some(&records[index]),
        _ => None,
    });
    if table_keys
        && let Some(r) = active
        && crate::appearance::take_copy(ui.ctx())
    {
        let usage = selected_index
            .and_then(|i| match listing.entries[i] {
                Entry::Process { ref usage, .. } => Some(usage),
                _ => None,
            })
            .expect("active process row");
        actions.push(Action::Copy(super::workspace::tsv_row(
            &state.columns,
            r,
            usage,
            details,
        )));
    }
    let can = active.is_some_and(controllable);
    let eco = selected_index.and_then(|i| match listing.entries[i] {
        Entry::Process { index, count, .. } => efficiency_target(&records[index], count),
        _ => None,
    });
    let end_shortcut = (unobstructed && consume(ui.ctx(), Modifiers::ALT, Key::E))
        || (table_keys && consume(ui.ctx(), Modifiers::NONE, Key::Delete));
    if end_shortcut
        && can
        && let Some(key) = *selected
    {
        actions.push(Action::End(key));
    }
    if unobstructed
        && consume(ui.ctx(), Modifiers::ALT, Key::V)
        && let Some((key, enable)) = eco
    {
        actions.push(Action::Efficiency(key, enable));
    }
    let command_width = |s: &str| {
        ui.painter()
            .layout_no_wrap(
                s.to_string(),
                TextStyle::Button.resolve(ui.style()),
                colors.text(),
            )
            .size()
            .x
            + 16.
            + 6.
            + 2. * ui.spacing().button_padding.x
    };
    let title = if details {
        Page::Details.title()
    } else {
        Page::Processes.title()
    };
    let controls_width = command_width("Запустить новую задачу")
        + command_width("Завершить задачу")
        + if details {
            0.
        } else {
            command_width("Режим эффективности")
        };
    let wide = ui.available_width()
        >= controls_width + command_width(title) + 64. + 5. * ui.spacing().item_spacing.x;
    ui.spacing_mut().item_spacing.y = 0.0;
    let toolbar = ui.allocate_ui_with_layout(
        vec2(ui.available_width(), 49.0),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.add_space(16.0);
            ui.label(super::section_title(ui, title));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(8.0);
                let more = ui
                    .menu_button(RichText::new("\u{E712}").font(glyph(17.0)), |ui| {
                        if ui
                            .button("Сводка выборки…")
                            .on_hover_text("Группировки и статистика (Ctrl+Shift+G)")
                            .clicked()
                        {
                            state.analysis.open = true;
                            ui.close();
                        }
                        ui.menu_button(tr("Выбрать столбцы"), |ui| {
                            column_menu(ui, state, details)
                        });
                        ui.menu_button(tr("Наборы столбцов"), |ui| {
                            super::workspace::profiles(ui, state, details)
                        });
                        ui.menu_button("Ширина и оформление", |ui| {
                            if ui.button(tr("Все столбцы по содержимому")).clicked()
                            {
                                super::workspace::fit_all(ui, state, &listing, records, details);
                                ui.close();
                            }
                            if ui.button(tr("Вернуть автоматические размеры")).clicked()
                            {
                                state.view.widths.clear();
                                ui.close();
                            }
                            ui.checkbox(&mut state.view.heat, tr("Подсветка нагрузки"));
                            ui.checkbox(&mut state.view.stripes, tr("Чередовать фон строк"));
                            ui.checkbox(&mut state.view.boundaries, tr("Разделители столбцов"));
                            ui.checkbox(
                                &mut state.view.follow,
                                tr("Удерживать выбранный процесс в поле зрения"),
                            );
                        });
                        let mut pins = state.pins_only;
                        if ui.checkbox(&mut pins, tr("Только закладки")).changed() {
                            state.only_pins(pins);
                        }
                        if ui
                            .add_enabled(
                                listing.matched > 0,
                                Button::new(tr("Копировать таблицу с заголовками")),
                            )
                            .clicked()
                        {
                            actions.push(Action::Copy(super::workspace::tsv(
                                &state.columns,
                                &listing,
                                records,
                                details,
                            )));
                            ui.close();
                        }
                        ui.menu_button("Другие форматы копирования", |ui| {
                            if menu_item(ui, "CSV для таблицы", listing.matched > 0) {
                                actions.push(Action::Copy(super::workspace::delimited(
                                    &state.columns,
                                    &listing,
                                    records,
                                    details,
                                    true,
                                )));
                            }
                            if menu_item(ui, "JSON с PID и временем запуска", listing.matched > 0)
                            {
                                actions.push(Action::Copy(super::workspace::json(
                                    &state.columns,
                                    &listing,
                                    records,
                                    details,
                                )));
                            }
                        });
                        if !details {
                            ui.checkbox(&mut state.grouped, tr("Группировать по типу"));
                            if menu_item(ui, "Развернуть всё", true) {
                                state.expand_all(records);
                            }
                            if menu_item(ui, "Свернуть всё", true) {
                                state.collapse_all();
                            }
                        }
                        if menu_item(ui, "Обновить  (F5)", true) {
                            actions.push(Action::Refresh);
                        }
                        if menu_item(ui, "Сравнить снимки процессов   Alt+9", true)
                        {
                            actions.push(Action::Snapshots);
                        }
                        ui.separator();
                        if menu_item(ui, "Открыть диспетчер задач Windows", true)
                        {
                            actions.push(Action::OpenNative);
                        }
                    })
                    .response
                    .on_hover_text("Дополнительные действия");
                more.widget_info(|| {
                    WidgetInfo::labeled(WidgetType::Button, true, "Дополнительные действия")
                });
                if !details
                    && command(
                        ui,
                        '\u{E8BE}',
                        "Режим эффективности",
                        "Alt+V",
                        wide,
                        eco.is_some(),
                    )
                    && let Some((key, enable)) = eco
                {
                    actions.push(Action::Efficiency(key, enable));
                }
                if command(ui, '\u{E733}', "Завершить задачу", "Alt+E", wide, can)
                    && let Some(key) = *selected
                {
                    actions.push(Action::End(key));
                }
                if command(
                    ui,
                    '\u{E710}',
                    "Запустить новую задачу",
                    "Alt+N",
                    wide,
                    true,
                ) {
                    actions.push(Action::Run);
                }
            });
        },
    );
    super::toolbar_border(ui, toolbar.response.rect, colors.border);
    if let Some(branch) = &state.branch {
        let exit = ui
            .horizontal(|ui| {
                ui.add_space(8.);
                let exit = ui
                    .button("Выйти из ветки")
                    .on_hover_text("Искать среди всех процессов с текущими фильтрами")
                    .clicked();
                let title = fmt_tr(
                    "Ветка: {0} · PID {1}",
                    &[branch.name.clone(), branch.key.pid.to_string()],
                );
                ui.add(Label::new(&title).truncate()).on_hover_text(&title);
                exit
            })
            .inner;
        if exit {
            state.set_branch(None);
            state.scroll_selected = true;
            ui.memory_mut(|m| m.request_focus(focus));
        }
    }
    if table_keys {
        if consume(ui.ctx(), Modifiers::CTRL, Key::D)
            && let Some(r) = active
        {
            state.toggle_pin(r.key);
        }
        if let Some(i) = selected_index
            && !details
            && let Entry::Process { index, count, .. } = listing.entries[i]
            && count > 1
        {
            let k = records[index].key;
            let open = state.is_expanded(k);
            if (!open && consume(ui.ctx(), Modifiers::NONE, Key::ArrowRight))
                || (open && consume(ui.ctx(), Modifiers::NONE, Key::ArrowLeft))
            {
                state.toggle_family(k);
            }
        }
        let stride = (ui.available_height() / crate::appearance::row_height(ui))
            .floor()
            .max(1.) as usize;
        for (k, back) in [
            (Key::Home, true),
            (Key::End, false),
            (Key::PageUp, true),
            (Key::PageDown, false),
        ] {
            if !consume(ui.ctx(), Modifiers::NONE, k) || listing.entries.is_empty() {
                continue;
            }
            let last = listing.entries.len() - 1;
            let from = match k {
                Key::Home => 0,
                Key::End => last,
                Key::PageUp => selected_index.unwrap_or(last).saturating_sub(stride),
                _ => selected_index.unwrap_or(0).saturating_add(stride).min(last),
            };
            let valid = |i: &usize| matches!(listing.entries[*i], Entry::Process { .. });
            let next = if k == Key::Home || (k == Key::PageDown && from < last) {
                (from..=last)
                    .find(valid)
                    .or_else(|| (0..=from).rev().find(valid))
            } else if back || k == Key::End {
                (0..=from)
                    .rev()
                    .find(valid)
                    .or_else(|| (from..=last).find(valid))
            } else {
                (0..=from).rev().find(valid)
            };
            if let Some(i) = next
                && let Entry::Process { index, .. } = listing.entries[i]
            {
                *selected = Some(records[index].key);
                selected_index = Some(i);
                state.scroll_selected = true;
                ui.memory_mut(|m| m.request_focus(focus));
            }
        }
        let down = consume(ui.ctx(), Modifiers::NONE, Key::ArrowDown);
        let up = consume(ui.ctx(), Modifiers::NONE, Key::ArrowUp);
        if down || up {
            let mut i = selected_index.map_or(
                if down {
                    -1
                } else {
                    listing.entries.len() as isize
                },
                |i| i as isize,
            );
            loop {
                i += if down { 1 } else { -1 };
                let Some(entry) = usize::try_from(i).ok().and_then(|i| listing.entries.get(i))
                else {
                    break;
                };
                if let Entry::Process { index, .. } = entry {
                    *selected = Some(records[*index].key);
                    selected_index = Some(i as usize);
                    state.scroll_selected = true;
                    ui.memory_mut(|m| m.request_focus(focus));
                    break;
                }
            }
        }
    }
    if listing.matched == 0 {
        ui.add_space(20.0);
        ui.vertical_centered(|ui| {
            if let Some(reason) = error {
                ui.colored_label(ui.visuals().error_fg_color, reason);
                if ui.button(tr("Повторить")).clicked() {
                    actions.push(Action::Refresh);
                }
                return;
            }
            if !waiting && state.branch.is_some() && listing.total == 0 {
                ui.weak(tr("Исходного процесса больше нет в текущем снимке."));
                return;
            }
            if let Some(field) = state.query_error() {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    fmt_tr("Проверьте выражение фильтра «{0}».", &[field.to_string()]),
                );
                if ui.button(tr("Очистить поиск")).clicked() {
                    query.clear();
                }
                return;
            }
            if waiting {
                tm_fluent::busy(ui, true);
            }
            ui.weak(if waiting {
                "Получение списка процессов…"
            } else if state.pins_only {
                "Нет подходящих процессов в закладках"
            } else if query.trim().is_empty() && state.filter == super::rows::QuickFilter::All {
                "Список процессов пуст"
            } else {
                "Процессы по запросу не найдены"
            });
            if !waiting
                && (!query.is_empty()
                    || state.pins_only
                    || state.filter != super::rows::QuickFilter::All)
                && ui.button(tr("Снять фильтры")).clicked()
            {
                query.clear();
                state.only_pins(false);
                state.set_filter(super::rows::QuickFilter::All);
            }
        });
        return jump;
    }

    let columns = state.columns.clone();
    let viewport_width = ui.available_width();
    let (widths, canvas) = super::workspace::layout(ui, &columns, &state.view, viewport_width);
    let grouped = !details;
    let dark = ui.visuals().dark_mode;
    let base_heat = if dark {
        Color32::from_gray(29)
    } else {
        Color32::from_rgb(252, 249, 235)
    };
    let max_heat = if dark {
        Color32::from_rgb(62, 73, 82)
    } else {
        Color32::from_rgb(253, 225, 163)
    };
    let row_height = crate::appearance::row_height(ui);
    let pixel = 1.0 / ui.ctx().pixels_per_point();
    ui.style_mut().interaction.selectable_labels = false;
    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
    let table_focus = ui.interact(
        ui.available_rect_before_wrap(),
        focus,
        Sense::focusable_noninteractive(),
    );
    table_focus.widget_info(|| {
        WidgetInfo::labeled(
            WidgetType::Other,
            true,
            if let Some(r) = active {
                fmt_tr(
                    "Список процессов: {0}, PID {1}.",
                    &[r.display_name.clone(), r.key.pid.to_string()],
                )
            } else {
                "Список процессов. Стрелки выбирают строку.".into()
            },
        )
    });
    if ui.input(|i| i.pointer.any_pressed()) {
        state.pressed = None;
    }
    if ui.memory(|m| m.has_focus(focus)) {
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                focus,
                EventFilter {
                    vertical_arrows: true,
                    horizontal_arrows: true,
                    ..Default::default()
                },
            )
        });
    }
    let scroll_source = crate::appearance::table_scroll_source(ui);
    ScrollArea::horizontal()
        .id_salt(("horizontal", details))
        .scroll_source(scroll_source)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_width(canvas);
            // Rows meet the fixed header edge-to-edge. ScrollArea's usual paint margin
            // would let a partial row cover the header and intercept its sort clicks.
            ui.visuals_mut().clip_rect_margin = 0.0;
            let focused = ui.memory(|m| m.has_focus(focus));
            let outline = ui.visuals().selection.stroke;
            let mut table = TableBuilder::new(ui)
                .id_salt(("process-table-fit", details))
                .sense(Sense::click())
                .resizable(false)
                .drag_to_scroll(scroll_source.drag)
                .striped(state.view.stripes)
                .auto_shrink([false, false])
                .cell_layout(Layout::left_to_right(Align::Center));
            if (state.scroll_selected || state.view.follow && state.followed != snapshot)
                && let Some(index) = selected_index
            {
                table = table.scroll_to_row(index, None);
            } else if query_changed {
                table = table.vertical_scroll_offset(0.);
            }
            state.followed = snapshot;
            state.scroll_selected = false;
            for &w in &widths {
                table = table.column(Column::exact(w).clip(true));
            }
            table
                .header(if details { 34.0 } else { 50.0 }, |mut row| {
                    for &f in &columns {
                        let mut clipped_title = false;
                        row.col(|ui| {
                            let rect = ui.max_rect();
                            let sorted = state.sort == f;
                            if sorted {
                                ui.painter().rect_filled(
                                    rect,
                                    0,
                                    if colors.contrast {
                                        colors.surface
                                    } else {
                                        colors.hover
                                    },
                                );
                            }
                            let ink = colors.text();
                            let title = f.title();
                            let anchor = if f.numeric() {
                                Align2::RIGHT_CENTER
                            } else {
                                Align2::LEFT_CENTER
                            };
                            if !details && let Some(total) = totals.header(f) {
                                let bounds = Rect::from_min_max(
                                    pos2(rect.left() + if sorted { 20. } else { 7. }, rect.top()),
                                    pos2(rect.right() - 8., rect.bottom() - 19.),
                                );
                                if super::fitted_text(
                                    ui,
                                    &total,
                                    FontId::proportional(16.),
                                    ink,
                                    bounds,
                                    anchor,
                                ) {
                                    ui.interact(
                                        bounds,
                                        ui.make_persistent_id(("total", f)),
                                        Sense::hover(),
                                    )
                                    .on_hover_text(total);
                                }
                            }
                            let left =
                                rect.left() + 8.0 + if details && sorted { 14.0 } else { 0.0 };
                            let right = rect.right() - 8.0;
                            let top = if details {
                                rect.top()
                            } else {
                                rect.bottom() - 21.0
                            };
                            clipped_title = super::fitted_text(
                                ui,
                                title,
                                TextStyle::Small.resolve(ui.style()),
                                ink,
                                Rect::from_min_max(pos2(left, top), pos2(right, rect.bottom())),
                                anchor,
                            );
                            if sorted {
                                ui.painter().text(
                                    pos2(rect.left() + 10.0, rect.top() + 5.0),
                                    Align2::LEFT_TOP,
                                    if state.descending {
                                        '\u{E70D}'
                                    } else {
                                        '\u{E70E}'
                                    },
                                    glyph(9.0),
                                    ink,
                                );
                                ui.painter().hline(
                                    rect.x_range(),
                                    rect.bottom() - 1.5 * pixel,
                                    Stroke::new(
                                        2. * pixel,
                                        if colors.contrast { ink } else { colors.accent },
                                    ),
                                );
                            }
                            super::toolbar_border(ui, rect, colors.border);
                            if state.view.boundaries {
                                ui.painter().vline(
                                    rect.right() - pixel / 2.,
                                    rect.y_range(),
                                    Stroke::new(pixel, colors.border),
                                );
                            }
                            let hit = Rect::from_min_max(
                                rect.min + vec2(4., 0.),
                                rect.max - vec2(5., 0.),
                            );
                            let resp = ui.interact(
                                hit,
                                ui.make_persistent_id(("sort", details, f)),
                                Sense::click(),
                            );
                            if resp.has_focus() {
                                ui.painter().rect_stroke(
                                    hit.shrink(1.),
                                    2,
                                    if colors.contrast {
                                        Stroke::new(2.0_f32, ink)
                                    } else {
                                        ui.visuals().selection.stroke
                                    },
                                    StrokeKind::Inside,
                                );
                            }
                            let resp = if f == Field::GpuDedicated
                                && let Some(comparison) = &vram_comparison
                            {
                                resp.on_hover_ui(|ui| vram_tooltip(ui, comparison))
                            } else if let Some(help) = f.help() {
                                resp.on_hover_text(format!("{}\n{help}", f.title()))
                            } else if clipped_title {
                                resp.on_hover_text(f.title())
                            } else {
                                resp
                            };
                            resp.widget_info(|| {
                                WidgetInfo::labeled(
                                    WidgetType::Button,
                                    true,
                                    format!(
                                        "{}{}",
                                        f.title(),
                                        if sorted {
                                            if state.descending {
                                                " · по убыванию"
                                            } else {
                                                " · по возрастанию"
                                            }
                                        } else {
                                            ""
                                        }
                                    ),
                                )
                            });
                            if resp.clicked() {
                                state.sort_by(f);
                            }
                            resp.context_menu(|ui| {
                                super::workspace::column_actions(
                                    ui, state, f, &listing, records, details,
                                );
                                ui.menu_button(tr("Выбрать столбцы"), |ui| {
                                    column_menu(ui, state, details)
                                });
                            });
                            super::workspace::divider(
                                ui, rect, state, f, details, &listing, records,
                            );
                        });
                    }
                })
                .body(|mut body| {
                    let overlay = body.ui_mut().painter().clone();
                    body.rows(row_height, listing.entries.len(), |mut row| {
                        match listing.entries[row.index()] {
                            Entry::Section(group, count) => {
                                for (i, _) in columns.iter().enumerate() {
                                    row.col(|ui| {
                                        if i == 0 {
                                            ui.add_space(7.0);
                                            ui.label(
                                                RichText::new(if state.sections(query)[group] {
                                                    "\u{E76C}"
                                                } else {
                                                    "\u{E70D}"
                                                })
                                                .font(glyph(10.0)),
                                            );
                                            ui.add_space(6.0);
                                            ui.add(
                                                Label::new(
                                                    RichText::new(format!(
                                                        "{} ({count})",
                                                        GROUP_NAMES[group]
                                                    ))
                                                    .strong(),
                                                )
                                                .truncate(),
                                            )
                                            .on_hover_text(format!(
                                                "{} ({count})",
                                                GROUP_NAMES[group]
                                            ));
                                        }
                                    });
                                }
                                if row.response().clicked() {
                                    state.toggle_section(group, query);
                                }
                            }
                            Entry::Process {
                                index,
                                count,
                                child,
                                ref usage,
                            } => {
                                let r = &records[index];
                                let active = *selected == Some(r.key);
                                row.set_selected(active);
                                let mut expand_click = false;
                                for &f in &columns {
                                    let (_, hit) = row.col(|ui| {
                                        let rect = ui.max_rect();
                                        if active {
                                            ui.visuals_mut().override_text_color =
                                                Some(colors.on_selected);
                                            if colors.contrast {
                                                ui.visuals_mut().weak_text_color =
                                                    Some(colors.on_selected);
                                            }
                                        }
                                        if !details
                                            && state.view.heat
                                            && !colors.contrast
                                            && f.metric()
                                            && !active
                                            && usage.value(f).is_some()
                                        {
                                            ui.painter().rect_filled(
                                                rect,
                                                0,
                                                base_heat.lerp_to_gamma(max_heat, usage.heat(f)),
                                            );
                                        }
                                        if f == Field::Name {
                                            if active {
                                                ui.painter().rect_filled(
                                                    Rect::from_center_size(
                                                        pos2(rect.left() + 2., rect.center().y),
                                                        vec2(
                                                            3.,
                                                            (rect.height() - 10.).clamp(6., 18.),
                                                        ),
                                                    ),
                                                    2,
                                                    if colors.contrast {
                                                        colors.on_selected
                                                    } else {
                                                        colors.accent
                                                    },
                                                );
                                            }
                                            ui.add_space(if child {
                                                50.0
                                            } else if details {
                                                8.0
                                            } else {
                                                16.0
                                            });
                                            if grouped && !child {
                                                if count > 1 {
                                                    let s = if state.is_expanded(r.key) {
                                                        '\u{E70D}'
                                                    } else {
                                                        '\u{E76C}'
                                                    };
                                                    let (box_, toggle) = ui.allocate_exact_size(
                                                        vec2(18., 22.),
                                                        Sense::click(),
                                                    );
                                                    ui.painter().text(
                                                        box_.center(),
                                                        Align2::CENTER_CENTER,
                                                        s,
                                                        glyph(11.),
                                                        ui.visuals().text_color(),
                                                    );
                                                    if toggle.has_focus() {
                                                        ui.painter().rect_stroke(
                                                            box_,
                                                            2,
                                                            ui.visuals().selection.stroke,
                                                            StrokeKind::Inside,
                                                        );
                                                    }
                                                    toggle.widget_info(|| {
                                                        WidgetInfo::labeled(
                                                            WidgetType::Button,
                                                            true,
                                                            fmt_tr(
                                                                "Ветвь {0}",
                                                                &[r.display_name.clone()],
                                                            ),
                                                        )
                                                    });
                                                    if toggle
                                                        .on_hover_text(
                                                            "Развернуть или свернуть ветвь (→ / ←)",
                                                        )
                                                        .clicked()
                                                    {
                                                        expand_click = true;
                                                    }
                                                } else {
                                                    ui.add_space(18.0);
                                                }
                                            }
                                            if let Some(icon) =
                                                icons.get(r.path.as_deref(), ui.ctx())
                                            {
                                                ui.add(Image::new((icon, vec2(17.0, 17.0))));
                                            } else {
                                                let (box_, _) = ui.allocate_exact_size(
                                                    vec2(17., 17.),
                                                    Sense::hover(),
                                                );
                                                ui.painter().text(
                                                    box_.center(),
                                                    Align2::CENTER_CENTER,
                                                    '\u{ECAA}',
                                                    glyph(15.),
                                                    ui.visuals().weak_text_color(),
                                                );
                                            }
                                            ui.add_space(6.0);
                                        }
                                        if f == Field::Status
                                            && !details
                                            && let Some(tooltip) = usage.status.tooltip()
                                        {
                                            efficiency_badge(
                                                ui,
                                                rect,
                                                cell(f, r, usage, details),
                                                tooltip,
                                                if active && colors.contrast {
                                                    colors.on_selected
                                                } else {
                                                    colors.green
                                                },
                                            );
                                        } else {
                                            let value = cell(f, r, usage, details);
                                            if f == Field::Name && state.pins.contains(&r.key) {
                                                ui.painter().circle_filled(
                                                    pos2(rect.left() + 4., rect.center().y),
                                                    2.5,
                                                    colors.accent,
                                                );
                                            }
                                            if f == Field::Name && count > 1 {
                                                family_name(ui, &value, count);
                                            } else if f.numeric() {
                                                numeric_cell(ui, f, &value, r, usage);
                                            } else {
                                                if f != Field::Name {
                                                    ui.add_space(8.0);
                                                }
                                                ui.add(
                                                    Label::new(&value)
                                                        .truncate()
                                                        .sense(Sense::hover()),
                                                )
                                                .on_hover_text(&value);
                                            }
                                        }
                                        if state.view.boundaries {
                                            ui.painter().vline(
                                                rect.right() - pixel / 2.,
                                                rect.y_range(),
                                                Stroke::new(pixel, colors.border),
                                            );
                                        }
                                    });
                                    if hit.secondary_clicked() {
                                        state.menu_field = Some((r.key, f));
                                    }
                                }
                                let response = row.response();
                                if response.contains_pointer()
                                    && response.ctx.input(|i| i.pointer.any_pressed())
                                {
                                    state.pressed = Some(r.key);
                                }
                                let same = state.pressed == Some(r.key);
                                if expand_click
                                    && (same || !response.ctx.input(|i| i.pointer.any_released()))
                                {
                                    state.toggle_family(r.key);
                                }
                                if active && focused {
                                    overlay.rect_stroke(
                                        response.rect.shrink(1.),
                                        2,
                                        outline,
                                        StrokeKind::Inside,
                                    );
                                }
                                if same && (response.clicked() || response.secondary_clicked()) {
                                    *selected = Some(r.key);
                                    response.ctx.memory_mut(|m| m.request_focus(focus));
                                }
                                if same && response.double_clicked() && !details && !expand_click {
                                    if count > 1 {
                                        state.toggle_family(r.key);
                                    } else if r.group == Group::App && r.key.created_at.is_some() {
                                        actions.push(Action::SwitchTo(r.key));
                                    }
                                }
                                // A refresh can reorder the table while its popup is open. Keep the
                                // menu attached to the original process identity through the refresh.
                                let mut menu_anchor = response;
                                menu_anchor.id = Id::new(("process-menu", details, r.key));
                                if same || !menu_anchor.secondary_clicked() {
                                    menu_anchor.context_menu(|ui| {
                                        ScrollArea::vertical()
                                            .id_salt(("process-actions", r.key))
                                            .max_height(
                                                (ui.ctx().screen_rect().height() - 40.).max(60.),
                                            )
                                            .show(ui, |ui| {
                                                if ui
                                                    .add_enabled(
                                                        r.key.created_at.is_some(),
                                                        Button::new(
                                                            if state.pins.contains(&r.key) {
                                                                "Убрать из закладок"
                                                            } else {
                                                                "В закладки (Ctrl+D)"
                                                            },
                                                        ),
                                                    )
                                                    .clicked()
                                                {
                                                    state.toggle_pin(r.key);
                                                    ui.close();
                                                }
                                                ui.menu_button(tr("Копировать"), |ui| {
                                                    if let Some((k, f)) = state.menu_field
                                                        && k == r.key
                                                        && menu_item(
                                                            ui,
                                                            &fmt_tr(
                                                                "Значение: {0}",
                                                                &[f.title().to_string()],
                                                            ),
                                                            true,
                                                        )
                                                    {
                                                        actions.push(Action::Copy(cell(
                                                            f, r, usage, details,
                                                        )));
                                                    }
                                                    if menu_item(ui, "Только PID", true) {
                                                        actions.push(Action::Copy(
                                                            r.key.pid.to_string(),
                                                        ));
                                                    }
                                                    if menu_item(
                                                        ui,
                                                        "Полный путь",
                                                        r.path.is_some(),
                                                    ) && let Some(p) = &r.path
                                                    {
                                                        actions.push(Action::Copy(p.clone()));
                                                    }
                                                });
                                                ui.menu_button(
                                                    "Связанные процессы",
                                                    |ui| {
                                                        let parent = records.iter().find(|p| {
                                                            p.key.pid == r.parent
                                                                && p.key
                                                                    .created_at
                                                                    .zip(r.key.created_at)
                                                                    .is_some_and(|(a, b)| a < b)
                                                        });
                                                        if menu_item(
                                                            ui,
                                                            "Перейти к родителю",
                                                            parent.is_some(),
                                                        ) {
                                                            jump = parent
                                                                .map(|p| Jump::Details(p.key));
                                                        }
                                                        if menu_item(
                                                            ui,
                                                            "Показать ветку в сведениях",
                                                            Branch::available(r.key),
                                                        ) {
                                                            jump = Some(Jump::Branch(r.key));
                                                        }
                                                        if menu_item(
                                                            ui,
                                                            "Показать дочерние PID",
                                                            true,
                                                        ) {
                                                            *query =
                                                                format!("parent:{}", r.key.pid);
                                                        }
                                                        if menu_item(
                                                            ui,
                                                            "По этому издателю",
                                                            !r.publisher.is_empty(),
                                                        ) {
                                                            *query = format!(
                                                                "publisher:\"{}\"",
                                                                r.publisher.replace('"', "")
                                                            );
                                                        }
                                                    },
                                                );
                                                ui.separator();
                                                let mut open = false;
                                                context(
                                                    ui, r, count, details, actions, &mut jump,
                                                    &mut open,
                                                );
                                                if open {
                                                    state.inspector =
                                                        Some((r.key, usage.members > 1));
                                                }
                                            });
                                    });
                                }
                            }
                        }
                    });
                });
        });
    jump
}

#[cfg(test)]
mod placement_test;
