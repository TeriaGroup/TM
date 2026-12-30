use super::{
    Histories, History, Theme, chart_for,
    lab::window_stats,
    recorder::SensorRecorder,
    workspace::{
        DashboardPreset, DashboardTile, ExperienceMode, PerformanceWorkspace, TileStyle,
        catalog_metrics, resolve_metric,
    },
};
use eframe::egui::{
    self, Align, Align2, Color32, Layout, Margin, Mesh, Pos2, Rect, RichText, Stroke, StrokeKind,
    Ui, Vec2,
};
use std::time::Instant;
use tm_windows::i18n::{fmt_tr, tr, translate};
use tm_windows::performance::{Kind, Snapshot, Unit};

#[derive(Default)]
pub(super) struct DashboardState {
    pub editing: bool,
    search: String,
    kind_filter: Option<Kind>,
    device_filter: Option<String>,
    unit_filter: Option<Unit>,
}

#[derive(Default)]
pub(super) struct DashboardAction {
    pub navigate_to: Option<String>,
}

pub(super) fn format_duration(d: std::time::Duration) -> String {
    let total = d.as_secs();
    format!("{:02}:{:02}", total / 60, total % 60)
}

pub(super) fn mode_switch(ui: &mut Ui, mode: &mut ExperienceMode) {
    let palette = tm_fluent::Palette::get(ui.ctx());
    let items = [
        (
            ExperienceMode::Basic,
            "Новичок",
            "Упрощённый вид: ключевые показатели, готовые пресеты и только основные вкладки.",
        ),
        (
            ExperienceMode::Expert,
            "Эксперт",
            "Полный доступ: конструктор дашборда, закрепление датчиков, запись CSV, все вкладки и тесты.",
        ),
    ];
    let font = egui::TextStyle::Small.resolve(ui.style());
    let btn_pad_x = 10.0_f32;
    let gap = 2.0_f32;
    let outer_pad_x = 3.0_f32;
    let btn_h = 22.0_f32;
    let outer_h = btn_h + 4.0;
    let widths: Vec<f32> = items
        .iter()
        .map(|(_, label, _)| {
            ui.fonts(|f| {
                f.layout_no_wrap(tr(label).to_owned(), font.clone(), palette.ink)
                    .size()
                    .x
            }) + btn_pad_x * 2.0
        })
        .collect();
    let total_w = outer_pad_x * 2.0 + widths.iter().sum::<f32>() + gap;
    let (pill_rect, _) = ui.allocate_exact_size(Vec2::new(total_w, outer_h), egui::Sense::hover());
    ui.painter().rect(
        pill_rect,
        6.0,
        palette.control,
        Stroke::new(1.0_f32, palette.border),
        StrokeKind::Inside,
    );
    let mut x = pill_rect.left() + outer_pad_x;
    let top = pill_rect.top() + 2.0;
    for ((value, label, tip), w) in items.into_iter().zip(widths) {
        let btn_rect = Rect::from_min_size(Pos2::new(x, top), Vec2::new(w, btn_h));
        let id = ui.make_persistent_id(("experience-mode-seg", label));
        let resp = ui.interact(btn_rect, id, egui::Sense::click());
        let selected = *mode == value;
        resp.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::WidgetType::SelectableLabel,
                ui.is_enabled(),
                selected,
                tr(label),
            )
        });
        if selected {
            ui.painter().rect(
                btn_rect,
                4.0,
                palette.selected,
                if palette.contrast {
                    Stroke::new(1.0_f32, palette.on_selected)
                } else {
                    Stroke::NONE
                },
                StrokeKind::Inside,
            );
        } else if resp.hovered() {
            ui.painter()
                .rect_filled(btn_rect, 4.0, ui.visuals().widgets.hovered.weak_bg_fill);
        }
        let text_color = if selected {
            palette.on_selected
        } else {
            palette.ink
        };
        ui.painter().text(
            btn_rect.center(),
            Align2::CENTER_CENTER,
            tr(label),
            font.clone(),
            text_color,
        );
        if resp.on_hover_text(tr(tip)).clicked() {
            *mode = value;
        }
        x += w + gap;
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn show(
    ui: &mut Ui,
    state: &mut DashboardState,
    workspace: &mut PerformanceWorkspace,
    recorder: &mut SensorRecorder,
    s: &Snapshot,
    history: &Histories,
    seconds: &mut u32,
    grid: &mut bool,
    mini_graphs: &mut bool,
    summary: &mut bool,
    freeze: &mut bool,
    launch_error: &mut Option<String>,
) -> DashboardAction {
    let mut action = DashboardAction::default();
    let expert = workspace.mode == ExperienceMode::Expert;
    if !expert {
        state.editing = false;
    }
    let tiles = workspace.active_tiles(s);
    let palette = tm_fluent::Palette::get(ui.ctx());

    egui::Frame::new()
        .inner_margin(Margin {
            left: 12,
            right: 14,
            top: 9,
            bottom: 6,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            // Header row
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.menu_button(tr("Вид"), |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt("dashboard-views")
                            .max_height((ui.ctx().screen_rect().height() - 40.).max(50.))
                            .show(ui, |ui| {
                                ui.checkbox(freeze, tr("Зафиксировать снимок")).on_hover_text(tr(
                                    "Остановить на текущем снимке графики и значения. Новые замеры продолжат собираться в фоне.",
                                ));
                                if ui.button(tr("Копировать сводку")).clicked() {
                                    ui.ctx().copy_text(SensorRecorder::export_window_csv(
                                        &tiles, s, history, *seconds,
                                    ));
                                    ui.close();
                                }
                                ui.checkbox(grid, tr("Сетка графика")).on_hover_text(tr(
                                    "Показывать координатную сетку на графиках производительности.",
                                ));
                                ui.checkbox(mini_graphs, tr("Мини-графики устройств"))
                                    .on_hover_text(tr(
                                        "Показывать мини-графики устройств в списке слева.",
                                    ));
                                ui.checkbox(summary, tr("Только графики")).on_hover_text(tr(
                                    "Скрыть карточки устройств и оставить только графики выбранного устройства.",
                                ));
                                ui.checkbox(
                                    &mut workspace.hide_inactive_devices,
                                    tr("Скрывать неактивные устройства"),
                                )
                                .on_hover_text(tr(
                                    "Сворачивать отключённые сетевые адаптеры, пустые vSwitch и USB-слоты без диска.",
                                ));
                                ui.separator();
                                for length in [30, 60, 120] {
                                    ui.radio_value(
                                        seconds,
                                        length,
                                        fmt_tr("{0} секунд", &[length.to_string()]),
                                    );
                                }
                                if expert {
                                    ui.separator();
                                    if ui.button(tr("Открыть монитор ресурсов")).clicked() {
                                        *launch_error =
                                            tm_windows::performance::open_resource_monitor()
                                                .err()
                                                .map(|e| e.to_string());
                                        ui.close();
                                    }
                                }
                            });
                    })
                    .response
                    .on_hover_text(tr("Параметры графиков"));
                    ui.add_space(6.0);
                    mode_switch(ui, &mut workspace.mode);
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add(
                            egui::Label::new(crate::appearance::section(ui, tr("Сводка"), 26.))
                                .truncate(),
                        );
                        if recorder.active() {
                            let elapsed = recorder
                                .elapsed()
                                .map(format_duration)
                                .unwrap_or_else(|| "00:00".into());
                            ui.add_space(6.0);
                            ui.colored_label(
                                ui.visuals().error_fg_color,
                                fmt_tr(
                                    "● Запись · {0} · {1}",
                                    &[elapsed, recorder.row_count().to_string()],
                                ),
                            );
                        }
                    });
                });
            });

            if *freeze {
                ui.horizontal_wrapped(|ui| {
                    ui.strong(tr("Снимок зафиксирован"));
                    if ui.button(tr("Вернуться к текущим")).clicked() {
                        *freeze = false;
                    }
                });
            }

            if let Some(message) = launch_error {
                ui.colored_label(ui.visuals().error_fg_color, message.as_str());
            }

            ui.add_space(6.0);
            // Toolbar: Fluent preset tabs on left, grouped Expert actions on right
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for preset in [
                    DashboardPreset::Basic,
                    DashboardPreset::GamingLoad,
                    DashboardPreset::Sensors,
                ] {
                    tm_fluent::tab(ui, &mut workspace.preset, preset, tr(preset.label()));
                }
                if workspace.preset == DashboardPreset::Custom {
                    let mut current = workspace.preset;
                    tm_fluent::tab(
                        ui,
                        &mut current,
                        DashboardPreset::Custom,
                        tr(DashboardPreset::Custom.label()),
                    );
                }
                if expert {
                    ui.add_space(4.0);
                    ui.separator();
                    ui.add_space(4.0);
                    let edit_clicked = if state.editing {
                        tm_fluent::accent_button(ui, tr("Готово"), true)
                            .on_hover_text(tr("Добавить, убрать или переставить датчики на Сводке."))
                            .clicked()
                    } else {
                        ui.button(tr("Настроить"))
                            .on_hover_text(tr("Добавить, убрать или переставить датчики на Сводке."))
                            .clicked()
                    };
                    if edit_clicked {
                        state.editing = !state.editing;
                    }
                    if recorder.active() {
                        if ui.button(tr("Остановить запись")).clicked() {
                            recorder.stop();
                        }
                    } else if ui
                        .add_enabled(!tiles.is_empty(), egui::Button::new(tr("Запись CSV")))
                        .on_hover_text(tr(
                            "Писать выбранные датчики Сводки в CSV-файл с расчётом мин/сред/макс за сессию.",
                        ))
                        .clicked()
                    {
                        recorder.start(&tiles, s, None);
                    }
                    if ui
                        .add_enabled(!tiles.is_empty(), egui::Button::new(tr("Копировать сводку")))
                        .clicked()
                    {
                        ui.ctx().copy_text(SensorRecorder::export_window_csv(
                            &tiles, s, history, *seconds,
                        ));
                    }
                }
            });

            if let Some(err) = &recorder.error {
                ui.colored_label(ui.visuals().error_fg_color, err);
            }
            if let Some((path, rows, elapsed)) = recorder.last_saved.clone() {
                ui.add_space(4.0);
                egui::Frame::new()
                    .fill(palette.surface)
                    .stroke(Stroke::new(1.0_f32, palette.border))
                    .corner_radius(4.0)
                    .inner_margin(Margin::symmetric(8, 5))
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            let file_name = path
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("sensors.csv");
                            ui.label(fmt_tr(
                                "Журнал сохранён: {0} ({1} записей за {2})",
                                &[
                                    file_name.to_owned(),
                                    rows.to_string(),
                                    format_duration(elapsed),
                                ],
                            ));
                            if ui.button(tr("Открыть папку")).clicked() {
                                SensorRecorder::open_folder(&path);
                            }
                            if let Some(summary_text) = &recorder.last_summary
                                && ui.button(tr("Копировать отчёт")).clicked()
                            {
                                ui.ctx().copy_text(summary_text.clone());
                            }
                            if ui.button("×").clicked() {
                                recorder.clear_notice();
                            }
                        });
                    });
            }

            if !expert {
                ui.add_space(2.0);
                ui.label(
                    RichText::new(tr(
                        "Показаны основные показатели. Переключитесь в «Эксперт», чтобы собирать свой набор датчиков и записывать CSV.",
                    ))
                    .small()
                    .weak(),
                );
            }

            ui.add_space(6.0);
            ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
            egui::ScrollArea::vertical()
                .id_salt("perf_dashboard_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if expert && state.editing {
                        constructor_panel(ui, state, workspace, s);
                        ui.add_space(10.0);
                    }
                    let mut active_tiles = workspace.active_tiles(s);
                    if active_tiles.is_empty() {
                        tm_fluent::notice(
                            ui,
                            tm_fluent::Tone::Info,
                            tr("На Сводке пока нет датчиков"),
                            if expert {
                                tr("Откройте «Настроить» или выберите готовый пресет сверху.")
                            } else {
                                tr("Выберите один из готовых пресетов сверху.")
                            },
                            |ui| {
                                if expert && ui.button(tr("Настроить")).clicked() {
                                    state.editing = true;
                                }
                                if ui.button(tr("Базовый")).clicked() {
                                    workspace.preset = DashboardPreset::Basic;
                                }
                            },
                        );
                        return;
                    }

                    let chart_tiles: Vec<(usize, &DashboardTile)> = active_tiles
                        .iter()
                        .enumerate()
                        .filter(|(_, t)| t.style == TileStyle::Chart)
                        .collect();
                    let compact_tiles: Vec<(usize, &DashboardTile)> = active_tiles
                        .iter()
                        .enumerate()
                        .filter(|(_, t)| t.style == TileStyle::Compact)
                        .collect();

                    let width = ui.available_width();
                    let mut move_op: Option<(usize, isize)> = None;
                    let mut remove_idx: Option<usize> = None;
                    let mut toggle_style_idx: Option<usize> = None;
                    let editing = expert && state.editing;

                    // Band 1: Live Chart Grid (uniform height within every row)
                    if !chart_tiles.is_empty() {
                        let cols = if width < 620.0 {
                            1
                        } else if chart_tiles.len() == 2 || chart_tiles.len() == 4 || width < 1080.0
                        {
                            2
                        } else {
                            3
                        };
                        let rows_count = chart_tiles.len().div_ceil(cols);
                        for row in 0..rows_count {
                            let start = row * cols;
                            let end = (start + cols).min(chart_tiles.len());
                            ui.columns(cols, |columns| {
                                for (offset, col_ui) in columns.iter_mut().enumerate() {
                                    let pos = start + offset;
                                    if pos >= end {
                                        continue;
                                    }
                                    let (real_idx, tile) = chart_tiles[pos];
                                    let out = draw_chart_tile(
                                        col_ui,
                                        tile,
                                        real_idx,
                                        active_tiles.len(),
                                        s,
                                        history,
                                        recorder,
                                        *seconds,
                                        *grid,
                                        expert,
                                        editing,
                                        palette,
                                    );
                                    if out.navigate_to.is_some() {
                                        action.navigate_to = out.navigate_to;
                                    }
                                    if let Some(delta) = out.move_delta {
                                        move_op = Some((real_idx, delta));
                                    }
                                    if out.remove {
                                        remove_idx = Some(real_idx);
                                    }
                                    if out.toggle_style {
                                        toggle_style_idx = Some(real_idx);
                                    }
                                }
                            });
                            ui.add_space(8.0);
                        }
                    }

                    // Band 2: Compact KPI Strip (uniform height within every row)
                    if !compact_tiles.is_empty() {
                        if !chart_tiles.is_empty() {
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(tr("Показатели и датчики"))
                                    .small()
                                    .weak()
                                    .strong(),
                            );
                            ui.add_space(4.0);
                        }
                        let max_cols = if width < 480.0 {
                            1
                        } else if width < 760.0 {
                            2
                        } else if width < 1060.0 {
                            3
                        } else if width < 1400.0 {
                            4
                        } else {
                            5
                        };
                        let cols = max_cols.min(compact_tiles.len().max(2));
                        let rows_count = compact_tiles.len().div_ceil(cols);
                        for row in 0..rows_count {
                            let start = row * cols;
                            let end = (start + cols).min(compact_tiles.len());
                            ui.columns(cols, |columns| {
                                for (offset, col_ui) in columns.iter_mut().enumerate() {
                                    let pos = start + offset;
                                    if pos >= end {
                                        continue;
                                    }
                                    let (real_idx, tile) = compact_tiles[pos];
                                    let out = draw_compact_tile(
                                        col_ui,
                                        tile,
                                        real_idx,
                                        active_tiles.len(),
                                        s,
                                        history,
                                        recorder,
                                        *seconds,
                                        expert,
                                        editing,
                                        palette,
                                    );
                                    if out.navigate_to.is_some() {
                                        action.navigate_to = out.navigate_to;
                                    }
                                    if let Some(delta) = out.move_delta {
                                        move_op = Some((real_idx, delta));
                                    }
                                    if out.remove {
                                        remove_idx = Some(real_idx);
                                    }
                                    if out.toggle_style {
                                        toggle_style_idx = Some(real_idx);
                                    }
                                }
                            });
                            ui.add_space(8.0);
                        }
                    }

                    if move_op.is_some() || remove_idx.is_some() || toggle_style_idx.is_some() {
                        workspace.materialize_custom(s);
                        active_tiles = workspace.tiles.clone();
                        if let Some((idx, delta)) = move_op {
                            let target = (idx as isize + delta)
                                .clamp(0, active_tiles.len().saturating_sub(1) as isize)
                                as usize;
                            if target != idx {
                                workspace.tiles.swap(idx, target);
                            }
                        }
                        if let Some(idx) = toggle_style_idx
                            && let Some(t) = workspace.tiles.get_mut(idx)
                        {
                            t.style = match t.style {
                                TileStyle::Chart => TileStyle::Compact,
                                TileStyle::Compact => TileStyle::Chart,
                            };
                        }
                        if let Some(idx) = remove_idx
                            && idx < workspace.tiles.len()
                        {
                            workspace.tiles.remove(idx);
                        }
                    }
                });
        });
    action
}

struct TileEvents {
    navigate_to: Option<String>,
    move_delta: Option<isize>,
    remove: bool,
    toggle_style: bool,
}

impl TileEvents {
    fn none() -> Self {
        Self {
            navigate_to: None,
            move_delta: None,
            remove: false,
            toggle_style: false,
        }
    }
}

fn tile_card_stroke(ui: &Ui, rect: Rect, accent: Color32, palette: tm_fluent::Palette) -> Stroke {
    let hovered = ui.rect_contains_pointer(rect);
    let color = if hovered && !palette.contrast {
        accent.gamma_multiply(0.55)
    } else {
        palette.border
    };
    Stroke::new(1.0_f32, color)
}

fn draw_device_dot_button(
    ui: &mut Ui,
    title: &str,
    accent: Color32,
    events: &mut TileEvents,
    resource_key: &str,
) {
    let (dot_rect, _) = ui.allocate_exact_size(Vec2::new(9.0, 14.0), egui::Sense::hover());
    ui.painter().circle_filled(dot_rect.center(), 3.5, accent);
    let resp = ui
        .add(
            egui::Button::new(RichText::new(title).small().color(accent))
                .frame(false)
                .truncate(),
        )
        .on_hover_text(tr("Перейти к устройству"));
    if resp.clicked() {
        events.navigate_to = Some(resource_key.to_owned());
    }
}

fn draw_tile_edit_controls(
    ui: &mut Ui,
    style: TileStyle,
    idx: usize,
    total: usize,
    events: &mut TileEvents,
) {
    ui.spacing_mut().item_spacing.x = 2.0;
    if ui
        .small_button("×")
        .on_hover_text(tr("Убрать со Сводки"))
        .clicked()
    {
        events.remove = true;
    }
    if ui
        .small_button(match style {
            TileStyle::Chart => tr("Плитка"),
            TileStyle::Compact => tr("График"),
        })
        .on_hover_text(tr("Переключить вид: график или компактная плитка"))
        .clicked()
    {
        events.toggle_style = true;
    }
    if ui
        .add_enabled(idx + 1 < total, egui::Button::new("→").small())
        .on_hover_text(tr("Сдвинуть позже"))
        .clicked()
    {
        events.move_delta = Some(1);
    }
    if ui
        .add_enabled(idx > 0, egui::Button::new("←").small())
        .on_hover_text(tr("Сдвинуть раньше"))
        .clicked()
    {
        events.move_delta = Some(-1);
    }
}

fn chart_scale_label(
    series: &tm_windows::performance::Series,
    history: Option<&History>,
    at: Instant,
    seconds: u32,
) -> String {
    let window = std::time::Duration::from_secs(u64::from(seconds));
    let max_val = history
        .into_iter()
        .flatten()
        .filter_map(|&(t, v)| {
            let age = at.checked_duration_since(t)?;
            (age <= window).then_some(v?).filter(|x| x.is_finite())
        })
        .chain(series.value.filter(|v| v.is_finite()));
    let upper = super::chart::scale(series.unit, series.limit, max_val);
    series.unit.format(Some(upper))
}

fn draw_footer_row(ui: &mut Ui, left_text: String, source_text: Option<&str>) {
    ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), 16.0),
        Layout::right_to_left(Align::Center),
        |ui| {
            if let Some(source) = source_text {
                ui.add(egui::Label::new(RichText::new(source).small().weak()).truncate())
                    .on_hover_text(source);
                ui.add_space(6.0);
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.add(egui::Label::new(RichText::new(&left_text).small().weak()).truncate())
                    .on_hover_text(&left_text);
            });
        },
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_chart_tile(
    ui: &mut Ui,
    tile: &DashboardTile,
    idx: usize,
    total: usize,
    s: &Snapshot,
    history: &Histories,
    recorder: &SensorRecorder,
    seconds: u32,
    grid: bool,
    expert: bool,
    editing: bool,
    palette: tm_fluent::Palette,
) -> TileEvents {
    let mut events = TileEvents::none();
    let resolved = resolve_metric(s, &tile.metric);
    let accent = resolved.as_ref().map_or(palette.muted, |m| {
        if palette.contrast {
            palette.ink
        } else {
            Theme::for_ui(m.kind, ui).line
        }
    });
    let frame_id = ui.make_persistent_id((
        "dash-chart-tile",
        &tile.metric.resource_key,
        &tile.metric.metric_key,
    ));
    let last_rect = ui
        .data(|d| d.get_temp::<Rect>(frame_id))
        .unwrap_or(Rect::NOTHING);
    let stroke = tile_card_stroke(ui, last_rect, accent, palette);

    let frame_resp = egui::Frame::new()
        .fill(palette.surface)
        .stroke(stroke)
        .corner_radius(6.0)
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let title = resolved
                .as_ref()
                .map_or(tile.metric.resource_key.as_str(), |m| {
                    m.resource_title.as_str()
                });
            let history_pts = resolved.as_ref().and_then(|m| {
                history
                    .get(&m.resource_key)
                    .and_then(|h| h.get(&m.series.key))
            });
            let scale_text = resolved
                .as_ref()
                .map(|m| chart_scale_label(&m.series, history_pts, s.at, seconds));

            // Row 1: dot + device title on left, edit controls or chart scale on right
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if editing {
                        draw_tile_edit_controls(ui, tile.style, idx, total, &mut events);
                    } else if let Some(scale) = &scale_text {
                        ui.add(
                            egui::Label::new(RichText::new(scale).small().weak()).selectable(false),
                        );
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 5.0;
                        draw_device_dot_button(
                            ui,
                            title,
                            accent,
                            &mut events,
                            &tile.metric.resource_key,
                        );
                    });
                });
            });

            // Row 2: metric label (1 truncated line)
            let metric_label = resolved.as_ref().map_or_else(
                || {
                    if tile.metric.fallback_label.is_empty() {
                        tile.metric.metric_key.clone()
                    } else {
                        translate(&tile.metric.fallback_label).into_owned()
                    }
                },
                |m| translate(&m.series.label).into_owned(),
            );
            ui.add(egui::Label::new(RichText::new(&metric_label).small().weak()).truncate())
                .on_hover_text(&metric_label);

            let Some(m) = &resolved else {
                // Row 3: value (single fixed line)
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), 28.0),
                    Layout::left_to_right(Align::BOTTOM),
                    |ui| {
                        ui.label(RichText::new("—").size(22.0).strong());
                    },
                );
                ui.add_space(4.0);
                // Row 4: exact 68px placeholder matching live plot height
                let (box_rect, _) = ui.allocate_exact_size(
                    Vec2::new(ui.available_width(), 68.0),
                    egui::Sense::hover(),
                );
                ui.painter().rect(
                    box_rect,
                    4.0,
                    palette.control.gamma_multiply(0.35),
                    Stroke::new(1.0_f32, palette.border.gamma_multiply(0.6)),
                    StrokeKind::Inside,
                );
                ui.painter().text(
                    box_rect.center(),
                    Align2::CENTER_CENTER,
                    tr("Нет свежего замера"),
                    egui::TextStyle::Small.resolve(ui.style()),
                    palette.muted,
                );
                if expert {
                    ui.add_space(4.0);
                    draw_footer_row(ui, tr("Ожидание замеров").to_owned(), None);
                }
                return;
            };

            let resource = s.resources.iter().find(|r| r.key == m.resource_key);
            let value_text = m.series.unit.format(m.series.value);
            // Row 3: big value + inline /limit (single fixed line)
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), 28.0),
                Layout::left_to_right(Align::BOTTOM),
                |ui| {
                    ui.label(RichText::new(&value_text).size(22.0).strong());
                    if let Some(limit) = m.series.limit.filter(|l| *l > 0.0)
                        && m.series.unit == Unit::Bytes
                    {
                        ui.weak(format!("/ {}", m.series.unit.format(Some(limit))));
                    }
                },
            );
            ui.add_space(4.0);
            // Row 4: exact 68px live chart
            let theme = Theme::for_ui(m.kind, ui);
            let series_ref = &m.series;
            if let Some(r) = resource {
                chart_for(history, r, &[series_ref], s.at, seconds, theme, grid).plot(ui, 68.0);
            } else {
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 68.0), egui::Sense::hover());
            }

            // Row 5: fixed 1-line Expert footer
            if expert {
                ui.add_space(4.0);
                let footer_left = if let Some(stat) = recorder.session_stat(&tile.metric) {
                    if stat.count >= 2 {
                        fmt_tr(
                            "Сессия: мин. {0} · сред. {1} · макс. {2}",
                            &[
                                series_ref.unit.format(Some(stat.min)),
                                series_ref.unit.format(Some(stat.mean)),
                                series_ref.unit.format(Some(stat.max)),
                            ],
                        )
                    } else {
                        tr("1 замер").to_owned()
                    }
                } else if let Some((n, [min, mean, max])) =
                    history_pts.and_then(|pts| window_stats(pts, s.at, seconds))
                {
                    if n >= 2 {
                        fmt_tr(
                            "мин. {0} · сред. {1} · макс. {2}",
                            &[
                                series_ref.unit.format(Some(min)),
                                series_ref.unit.format(Some(mean)),
                                series_ref.unit.format(Some(max)),
                            ],
                        )
                    } else {
                        tr("1 замер").to_owned()
                    }
                } else {
                    tr("Ожидание замеров").to_owned()
                };
                draw_footer_row(ui, footer_left, m.source);
            }
        });
    ui.data_mut(|d| d.insert_temp(frame_id, frame_resp.response.rect));
    events
}

#[allow(clippy::too_many_arguments)]
fn paint_borderless_sparkline(
    ui: &Ui,
    rect: Rect,
    history: Option<&History>,
    at: Instant,
    seconds: u32,
    accent: Color32,
    palette: tm_fluent::Palette,
    has_value: bool,
) {
    let window = std::time::Duration::from_secs(u64::from(seconds));
    let span_s = window.as_secs_f32().max(1.0);
    let pts: Vec<(f32, f64)> = history
        .into_iter()
        .flatten()
        .filter_map(|&(stamp, val)| {
            let v = val.filter(|v| v.is_finite())?;
            let age = at.checked_duration_since(stamp)?;
            if age > window {
                return None;
            }
            let x_frac = (1.0 - age.as_secs_f32() / span_s).clamp(0.0, 1.0);
            Some((x_frac, v))
        })
        .collect();

    if pts.len() < 2 {
        let mid_y = rect.center().y + 2.0;
        let line_color = palette.border.gamma_multiply(0.5);
        ui.painter()
            .hline(rect.x_range(), mid_y, Stroke::new(1.0_f32, line_color));
        if has_value {
            ui.painter()
                .circle_filled(Pos2::new(rect.right() - 2.5, mid_y), 2.5, accent);
        }
        return;
    }

    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for &(_, v) in &pts {
        lo = lo.min(v);
        hi = hi.max(v);
    }
    let pad_range = if (hi - lo).abs() < 1e-6 {
        (lo - 1.0, hi + 1.0)
    } else {
        let pad = (hi - lo) * 0.12;
        (lo - pad, hi + pad)
    };
    let (y_min, y_max) = pad_range;
    let denom = (y_max - y_min).max(1e-6);

    let inner = rect.shrink2(Vec2::new(1.0, 2.0));
    let screen_pts: Vec<Pos2> = pts
        .iter()
        .map(|&(xf, v)| {
            let x = inner.left() + inner.width() * xf;
            let yf = ((v - y_min) / denom).clamp(0.0, 1.0) as f32;
            let y = inner.bottom() - inner.height() * yf;
            Pos2::new(x, y)
        })
        .collect();

    // Translucent area under the sparkline (no outer border box).
    if !palette.contrast {
        let fill_color = accent.gamma_multiply(0.14);
        let mut mesh = Mesh::default();
        for pair in screen_pts.windows(2) {
            let p0 = pair[0];
            let p1 = pair[1];
            let b0 = Pos2::new(p0.x, inner.bottom());
            let b1 = Pos2::new(p1.x, inner.bottom());
            let base = mesh.vertices.len() as u32;
            mesh.colored_vertex(p0, fill_color);
            mesh.colored_vertex(p1, fill_color);
            mesh.colored_vertex(b1, Color32::TRANSPARENT);
            mesh.colored_vertex(b0, Color32::TRANSPARENT);
            mesh.add_triangle(base, base + 1, base + 2);
            mesh.add_triangle(base, base + 2, base + 3);
        }
        ui.painter().add(mesh);
    }

    ui.painter()
        .add(egui::Shape::line(screen_pts, Stroke::new(1.5_f32, accent)));
}

#[allow(clippy::too_many_arguments)]
fn draw_compact_tile(
    ui: &mut Ui,
    tile: &DashboardTile,
    idx: usize,
    total: usize,
    s: &Snapshot,
    history: &Histories,
    recorder: &SensorRecorder,
    seconds: u32,
    expert: bool,
    editing: bool,
    palette: tm_fluent::Palette,
) -> TileEvents {
    let mut events = TileEvents::none();
    let resolved = resolve_metric(s, &tile.metric);
    let accent = resolved.as_ref().map_or(palette.muted, |m| {
        if palette.contrast {
            palette.ink
        } else {
            Theme::for_ui(m.kind, ui).line
        }
    });
    let frame_id = ui.make_persistent_id((
        "dash-compact-tile",
        &tile.metric.resource_key,
        &tile.metric.metric_key,
    ));
    let last_rect = ui
        .data(|d| d.get_temp::<Rect>(frame_id))
        .unwrap_or(Rect::NOTHING);
    let stroke = tile_card_stroke(ui, last_rect, accent, palette);

    let frame_resp = egui::Frame::new()
        .fill(palette.surface)
        .stroke(stroke)
        .corner_radius(6.0)
        .inner_margin(Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let title = resolved
                .as_ref()
                .map_or(tile.metric.resource_key.as_str(), |m| {
                    m.resource_title.as_str()
                });
            let source_text = resolved.as_ref().and_then(|m| m.source);

            // Row 1: dot + device title (full width when not editing so long names fit)
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if editing {
                        draw_tile_edit_controls(ui, tile.style, idx, total, &mut events);
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 5.0;
                        draw_device_dot_button(
                            ui,
                            title,
                            accent,
                            &mut events,
                            &tile.metric.resource_key,
                        );
                    });
                });
            });

            // Row 2: metric label (1 truncated line)
            let metric_label = resolved.as_ref().map_or_else(
                || {
                    if tile.metric.fallback_label.is_empty() {
                        tile.metric.metric_key.clone()
                    } else {
                        translate(&tile.metric.fallback_label).into_owned()
                    }
                },
                |m| translate(&m.series.label).into_owned(),
            );
            ui.add(egui::Label::new(RichText::new(&metric_label).small().weak()).truncate())
                .on_hover_text(&metric_label);

            let Some(m) = &resolved else {
                // Row 3: value
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), 26.0),
                    Layout::left_to_right(Align::BOTTOM),
                    |ui| {
                        ui.label(RichText::new("—").size(21.0).strong());
                    },
                );
                ui.add_space(3.0);
                // Row 4: exact 20px visual slot
                let (slot, _) = ui.allocate_exact_size(
                    Vec2::new(ui.available_width(), 20.0),
                    egui::Sense::hover(),
                );
                ui.painter().hline(
                    slot.x_range(),
                    slot.center().y + 2.0,
                    Stroke::new(1.0_f32, palette.border.gamma_multiply(0.5)),
                );
                if expert {
                    ui.add_space(2.0);
                    draw_footer_row(ui, tr("Ожидание замеров").to_owned(), None);
                }
                return;
            };

            let series_ref = &m.series;
            let value_text = series_ref.unit.format(series_ref.value);
            // Row 3: big value + inline /limit
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), 26.0),
                Layout::left_to_right(Align::BOTTOM),
                |ui| {
                    ui.label(RichText::new(&value_text).size(21.0).strong());
                    if let Some(limit) = series_ref.limit.filter(|l| *l > 0.0)
                        && series_ref.unit == Unit::Bytes
                    {
                        ui.weak(format!("/ {}", series_ref.unit.format(Some(limit))));
                    }
                },
            );
            ui.add_space(3.0);

            // Row 4: exact 20px visual slot (progress bar for bounded metrics, borderless sparkline otherwise)
            let (slot, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 20.0), egui::Sense::hover());
            let bounded_limit = series_ref
                .limit
                .filter(|l| *l > 0.0)
                .or((series_ref.unit == Unit::Percent).then_some(100.0));
            if let Some(limit) = bounded_limit {
                let frac = series_ref
                    .value
                    .filter(|v| v.is_finite())
                    .map_or(0.0, |v| (v / limit).clamp(0.0, 1.0) as f32);
                let bar = Rect::from_center_size(slot.center(), Vec2::new(slot.width(), 6.0));
                ui.painter()
                    .rect_filled(bar, 3.0, palette.border.gamma_multiply(0.45));
                if frac > 0.0 {
                    let fill = Rect::from_min_size(
                        bar.min,
                        Vec2::new((bar.width() * frac).max(3.0), bar.height()),
                    );
                    ui.painter().rect_filled(fill, 3.0, accent);
                }
            } else {
                let history_pts = history
                    .get(&m.resource_key)
                    .and_then(|h| h.get(&series_ref.key));
                paint_borderless_sparkline(
                    ui,
                    slot,
                    history_pts,
                    s.at,
                    seconds,
                    accent,
                    palette,
                    series_ref.value.is_some(),
                );
            }

            // Row 5: fixed 1-line Expert footer
            if expert {
                ui.add_space(2.0);
                let history_pts = history
                    .get(&m.resource_key)
                    .and_then(|h| h.get(&series_ref.key));
                let footer_left = if let Some(stat) = recorder.session_stat(&tile.metric) {
                    if stat.count >= 2 {
                        fmt_tr(
                            "мин. {0} · макс. {1}",
                            &[
                                series_ref.unit.format(Some(stat.min)),
                                series_ref.unit.format(Some(stat.max)),
                            ],
                        )
                    } else {
                        tr("1 замер").to_owned()
                    }
                } else if let Some((n, [min, _, max])) =
                    history_pts.and_then(|pts| window_stats(pts, s.at, seconds))
                {
                    if n >= 2 {
                        fmt_tr(
                            "мин. {0} · макс. {1}",
                            &[
                                series_ref.unit.format(Some(min)),
                                series_ref.unit.format(Some(max)),
                            ],
                        )
                    } else {
                        tr("1 замер").to_owned()
                    }
                } else {
                    tr("Ожидание замеров").to_owned()
                };
                draw_footer_row(ui, footer_left, source_text);
            }
        });
    ui.data_mut(|d| d.insert_temp(frame_id, frame_resp.response.rect));
    events
}

fn constructor_panel(
    ui: &mut Ui,
    state: &mut DashboardState,
    workspace: &mut PerformanceWorkspace,
    s: &Snapshot,
) {
    let palette = tm_fluent::Palette::get(ui.ctx());
    egui::Frame::new()
        .fill(palette.surface)
        .stroke(Stroke::new(1.0_f32, palette.border))
        .corner_radius(6.0)
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.strong(tr("Конструктор Сводки"));
                ui.weak(tr(
                    "Добавляйте графики или компактные плитки с любых устройств.",
                ));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button(tr("Готово")).clicked() {
                        state.editing = false;
                    }
                    if ui.button(tr("Сбросить к пресету")).clicked() {
                        workspace.preset = DashboardPreset::Basic;
                        workspace.tiles.clear();
                    }
                });
            });
            ui.add_space(4.0);
            // Quick device category chips
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for (kind, label) in [
                    (None, "Все"),
                    (Some(Kind::Cpu), "ЦП"),
                    (Some(Kind::Memory), "Память"),
                    (Some(Kind::Gpu), "GPU"),
                    (Some(Kind::Disk), "Диски"),
                    (Some(Kind::Network), "Сеть"),
                ] {
                    if ui
                        .selectable_label(state.kind_filter == kind, tr(label))
                        .clicked()
                    {
                        state.kind_filter = kind;
                        if let Some(k) = kind
                            && state.device_filter.as_deref().is_some_and(|dk| {
                                s.resources.iter().find(|r| r.key == dk).map(|r| r.kind) != Some(k)
                            })
                        {
                            state.device_filter = None;
                        }
                    }
                }
            });
            ui.add_space(4.0);
            let catalog = catalog_metrics(s);
            ui.horizontal_wrapped(|ui| {
                let id = ui.make_persistent_id("dashboard-constructor-search");
                tm_fluent::search_field(
                    ui,
                    id,
                    &mut state.search,
                    "Название датчика или устройства",
                    |ui, input| {
                        ui.add(
                            input
                                .hint_text(tr("Название датчика или устройства"))
                                .desired_width(ui.available_width().min(220.0)),
                        )
                    },
                );
                let current_device = state
                    .device_filter
                    .as_deref()
                    .and_then(|k| s.resources.iter().find(|r| r.key == k))
                    .map_or(tr("Все устройства"), |r| r.title.as_str());
                egui::ComboBox::from_id_salt("dashboard-constructor-device")
                    .selected_text(current_device)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut state.device_filter, None, tr("Все устройства"));
                        for r in &s.resources {
                            if state.kind_filter.is_none_or(|k| r.kind == k) {
                                ui.selectable_value(
                                    &mut state.device_filter,
                                    Some(r.key.clone()),
                                    &r.title,
                                );
                            }
                        }
                    });
                let types = [
                    (Unit::Percent, "Проценты"),
                    (Unit::Celsius, "Температура"),
                    (Unit::Watts, "Мощность"),
                    (Unit::Volts, "Напряжение"),
                    (Unit::Mhz, "Частота"),
                    (Unit::Rpm, "Обороты"),
                    (Unit::Bytes, "Объём"),
                    (Unit::BytesPerSecond, "Скорость в байтах"),
                    (Unit::BitsPerSecond, "Скорость в битах"),
                ];
                let current_unit = types
                    .iter()
                    .find(|(u, _)| Some(*u) == state.unit_filter)
                    .map_or(tr("Все величины"), |(_, l)| tr(l));
                egui::ComboBox::from_id_salt("dashboard-constructor-unit")
                    .selected_text(current_unit)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut state.unit_filter, None, tr("Все величины"));
                        for (u, label) in types {
                            if Some(u) == state.unit_filter
                                || catalog.iter().any(|m| m.series.unit == u)
                            {
                                ui.selectable_value(&mut state.unit_filter, Some(u), tr(label));
                            }
                        }
                    });
            });
            ui.add_space(4.0);
            let q = state.search.trim().to_lowercase();
            let filtered: Vec<_> = catalog
                .into_iter()
                .filter(|m| {
                    state.kind_filter.is_none_or(|k| m.kind == k)
                        && state
                            .device_filter
                            .as_deref()
                            .is_none_or(|k| m.resource_key == k)
                        && state.unit_filter.is_none_or(|u| m.series.unit == u)
                        && (q.is_empty() || {
                            let hay = format!(
                                "{} {} {} {} {}",
                                m.resource_title,
                                m.series.label,
                                translate(&m.series.label),
                                m.source.unwrap_or(""),
                                m.series.key
                            )
                            .to_lowercase();
                            q.split_whitespace().all(|tok| hay.contains(tok))
                        })
                })
                .collect();
            egui::ScrollArea::vertical()
                .id_salt("dashboard-constructor-list")
                .max_height(210.0)
                .show(ui, |ui| {
                    if filtered.is_empty() {
                        ui.weak(tr("Нет датчиков по выбранным условиям."));
                        return;
                    }
                    egui::Grid::new("dashboard-constructor-grid")
                        .striped(true)
                        .num_columns(4)
                        .spacing([10.0, 4.0])
                        .show(ui, |ui| {
                            for m in &filtered {
                                let label = format!(
                                    "{} · {}",
                                    m.resource_title,
                                    translate(&m.series.label)
                                );
                                ui.label(label);
                                ui.label(m.series.unit.format(m.series.value));
                                ui.weak(m.source.unwrap_or("Windows"));
                                let on_dash = workspace.has_dashboard_metric(
                                    s,
                                    &m.resource_key,
                                    &m.series.key,
                                );
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0;
                                    if on_dash {
                                        if ui.small_button(tr("Убрать")).clicked() {
                                            workspace.toggle_dashboard_metric(
                                                s,
                                                &m.resource_key,
                                                &m.series.key,
                                                &m.series.label,
                                                TileStyle::Chart,
                                            );
                                        }
                                    } else {
                                        if ui.small_button(tr("+ График")).clicked() {
                                            workspace.toggle_dashboard_metric(
                                                s,
                                                &m.resource_key,
                                                &m.series.key,
                                                &m.series.label,
                                                TileStyle::Chart,
                                            );
                                        }
                                        if ui.small_button(tr("+ Плитка")).clicked() {
                                            workspace.toggle_dashboard_metric(
                                                s,
                                                &m.resource_key,
                                                &m.series.key,
                                                &m.series.label,
                                                TileStyle::Compact,
                                            );
                                        }
                                    }
                                });
                                ui.end_row();
                            }
                        });
                });
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::performance::workspace::tests::sample_snapshot;
    use eframe::egui::{CentralPanel, Context, Pos2, RawInput};

    #[test]
    fn mode_switch_renders_basic_to_the_left_of_expert_inside_rtl_header() {
        let ctx = Context::default();
        let mut mode = ExperienceMode::Expert;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(720., 80.))),
            ..Default::default()
        };
        let out = ctx.run(input, |ctx| {
            CentralPanel::default().show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let _ = ui.menu_button("Вид", |_| {});
                        ui.add_space(6.0);
                        mode_switch(ui, &mut mode);
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            ui.add(egui::Label::new(RichText::new("Сводка").size(26.0)).truncate());
                        });
                    });
                });
            });
        });
        let find = |needle: &str| {
            out.shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.job.text == needle => {
                        Some((t.pos.x, t.pos.x + t.galley.size().x, t.galley.elided))
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing label {needle}"))
        };
        let (title_x, title_right, title_elided) = find("Сводка");
        let (basic_x, _, _) = find("Новичок");
        let (expert_x, _, _) = find("Эксперт");
        let (view_x, _, _) = find("Вид");
        assert!(!title_elided, "Сводка title must not be elided");
        assert!(
            title_x < title_right && title_right + 10.0 < basic_x,
            "mode_switch must not crush Сводка: title={title_x}..{title_right}, basic={basic_x}"
        );
        assert!(
            basic_x < expert_x && expert_x < view_x,
            "expected Новичок < Эксперт < Вид, got {basic_x} / {expert_x} / {view_x}"
        );
    }

    #[test]
    fn switching_to_basic_mode_hides_constructor_and_expert_controls() {
        let s = sample_snapshot();
        let h = Histories::new();
        let mut state = DashboardState {
            editing: true,
            ..Default::default()
        };
        let mut ws = PerformanceWorkspace {
            mode: ExperienceMode::Expert,
            ..Default::default()
        };
        let mut rec = SensorRecorder::default();
        let (mut secs, mut grid, mut mini, mut sum, mut freeze) = (60, true, true, false, false);
        let mut err = None;
        let ctx = Context::default();
        let mut run = |ws: &mut PerformanceWorkspace, state: &mut DashboardState| {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1100., 760.))),
                ..Default::default()
            };
            ctx.run(input, |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    show(
                        ui,
                        state,
                        ws,
                        &mut rec,
                        &s,
                        &h,
                        &mut secs,
                        &mut grid,
                        &mut mini,
                        &mut sum,
                        &mut freeze,
                        &mut err,
                    );
                });
            })
        };
        let expert_out = run(&mut ws, &mut state);
        let expert_text: String = expert_out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some(t.galley.job.text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join(" ");
        assert!(expert_text.contains("Конструктор Сводки"));
        assert!(expert_text.contains("Запись CSV"));

        ws.mode = ExperienceMode::Basic;
        let basic_out = run(&mut ws, &mut state);
        let basic_text: String = basic_out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some(t.galley.job.text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join(" ");
        assert!(!state.editing);
        assert!(!basic_text.contains("Конструктор Сводки"));
        assert!(!basic_text.contains("Запись CSV"));
    }

    #[test]
    fn apply_workspace_and_overview_details_follow_experience_mode() {
        let mut s = sample_snapshot();
        s.resources[0].details = vec![
            ("Частота".into(), "5,47 ГГц".into()),
            ("Базовая частота".into(), "4,30 ГГц".into()),
            ("Сокетов".into(), "1".into()),
            ("Ядер".into(), "16".into()),
            ("Логических процессоров".into(), "32".into()),
            ("Кэш L1".into(), "1,25 МиБ".into()),
            ("Кэш L2".into(), "16 МиБ".into()),
            ("Кэш L3".into(), "192 МиБ".into()),
            ("Процессы".into(), "300".into()),
        ];

        let mut p = crate::performance::Performance::default();
        p.ingest(s);

        let mut ws = PerformanceWorkspace {
            prefer_dashboard: true,
            mode: ExperienceMode::Basic,
            ..Default::default()
        };
        ws.toggle_overview_pin("cpu", "cpu-0-power");
        p.apply_workspace(ws);
        assert_eq!(p.selected, crate::performance::workspace::DASHBOARD_KEY);

        p.selected = "cpu".into();
        let ctx = Context::default();
        let render = |p: &mut crate::performance::Performance| {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1100., 1400.))),
                ..Default::default()
            };
            ctx.run(input, |ctx| {
                CentralPanel::default().show(ctx, |ui| p.show(ui));
            })
            .shapes
            .into_iter()
            .filter_map(|s| match s.shape {
                egui::Shape::Text(t) => Some(t.galley.job.text.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join(" ")
        };

        let basic_text = render(&mut p);
        assert!(
            basic_text.contains("Все характеристики ("),
            "basic_text={basic_text}"
        );
        assert!(
            basic_text.contains("Закреплённые датчики"),
            "basic_text={basic_text}"
        );

        p.workspace.mode = ExperienceMode::Expert;
        let expert_text = render(&mut p);
        assert!(
            !expert_text.contains("Все характеристики ("),
            "expert_text={expert_text}"
        );
        assert!(expert_text.contains("Кэш L3"), "expert_text={expert_text}");
        assert!(
            expert_text.contains("Закреплённые датчики"),
            "expert_text={expert_text}"
        );
    }
}
