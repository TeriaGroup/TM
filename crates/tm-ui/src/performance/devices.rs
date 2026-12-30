use super::{
    Histories, Theme, chart_for,
    workspace::{DASHBOARD_KEY, DeviceActivityTracker, ExperienceMode, PerformanceWorkspace},
};
use eframe::egui::{
    self, Color32, FontId, Key, Layout, Modifiers, Rect, RichText, Sense, Stroke, Ui, Vec2,
};
use std::time::Instant;
use tm_windows::i18n::{fmt_tr, tr};
use tm_windows::performance::{Kind, Resource, Series, Unit};

pub(super) const MIN_WIDTH: f32 = 170.0;
pub(super) const GAP: f32 = 12.0;
pub(super) const DETAIL_MIN: f32 = 318.0;
const DIVIDER: &str = "task-manager-performance-device-divider";

#[derive(Default)]
pub(super) struct Drag {
    visible: f32,
    offset: f32,
}
pub(super) struct Pane {
    pub preferred: f32,
    drag: Option<Drag>,
}
impl Default for Pane {
    fn default() -> Self {
        Self {
            preferred: super::DEFAULT_DEVICE_WIDTH,
            drag: None,
        }
    }
}

impl Pane {
    pub fn set_preferred(&mut self, width: f32) {
        self.preferred = if width.is_finite() && width >= MIN_WIDTH {
            width
        } else {
            super::DEFAULT_DEVICE_WIDTH
        };
    }
    pub fn separator(&mut self, ui: &mut Ui, area: Rect, summary: bool) -> Option<f32> {
        let upper = area.width() - GAP - DETAIL_MIN;
        if summary || upper < MIN_WIDTH {
            self.drag = None;
            return None;
        }
        let visible = |p: f32| p.clamp(MIN_WIDTH, upper);
        let width = visible(
            self.drag
                .as_ref()
                .map_or(self.preferred, |drag| drag.visible),
        );
        let handle = Rect::from_min_size(
            egui::pos2(area.left() + width, area.top()),
            Vec2::new(GAP, area.height()),
        );
        let response = ui.interact(handle, egui::Id::new(DIVIDER), Sense::click_and_drag());
        response.widget_info(|| {
            egui::WidgetInfo::slider(true, f64::from(width), "Ширина списка устройств")
        });
        let pointer = ui.input(|i| i.pointer.interact_pos());
        if response.drag_started() {
            let origin = ui
                .input(|i| i.pointer.press_origin())
                .unwrap_or(handle.center());
            self.drag = Some(Drag {
                visible: width,
                offset: origin.x - handle.left(),
            });
            response.request_focus();
        }
        if (response.dragged() || response.drag_stopped())
            && let (Some(d), Some(pos)) = (&mut self.drag, pointer)
        {
            d.visible = visible(pos.x - area.left() - d.offset);
        }
        if response.drag_stopped()
            && let Some(d) = self.drag.take()
        {
            self.preferred = d.visible;
        }
        if response.clicked() {
            response.request_focus();
        }
        if response.double_clicked() {
            self.preferred = super::DEFAULT_DEVICE_WIDTH;
            self.drag = None;
        }
        if response.has_focus() && self.drag.is_none() {
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(
                    response.id,
                    egui::EventFilter {
                        horizontal_arrows: true,
                        ..Default::default()
                    },
                )
            });
            ui.input_mut(|i| {
                if i.consume_key(Modifiers::NONE, Key::ArrowLeft) {
                    self.preferred = visible(width - 12.0);
                }
                if i.consume_key(Modifiers::NONE, Key::ArrowRight) {
                    self.preferred = visible(width + 12.0);
                }
                if i.consume_key(Modifiers::NONE, Key::Home) {
                    self.preferred = super::DEFAULT_DEVICE_WIDTH;
                }
            });
        }
        let width = visible(self.drag.as_ref().map_or(self.preferred, |d| d.visible));
        let hot = response.hovered() || response.dragged();
        let x = area.left() + width + GAP * 0.5;
        let border = ui.visuals().widgets.noninteractive.bg_stroke.color;
        ui.painter()
            .vline(x, area.y_range(), Stroke::new(1.0_f32, border));
        if hot || response.has_focus() {
            let middle =
                Rect::from_center_size(egui::pos2(x, area.center().y), Vec2::new(3.0, 28.0));
            ui.painter()
                .rect_filled(middle, 2.0, ui.visuals().selection.stroke.color);
        }
        if hot {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
        response.on_hover_text("Ширина списка устройств. Двойной щелчок — исходная ширина.");
        Some(width)
    }
}

fn detail<'a>(r: &'a Resource, label: &str) -> Option<&'a str> {
    r.details
        .iter()
        .find(|(key, _)| key == label)
        .map(|(_, v)| v.as_str())
}
fn metric(r: &Resource, key: &str) -> Option<String> {
    r.series
        .iter()
        .find(|s| s.key == key && s.value.is_some())
        .map(|s| s.unit.format(s.value))
}

fn summary(r: &Resource) -> (String, Option<String>) {
    let Some(primary) = r.series.first() else {
        return ("Нет счётчиков".into(), None);
    };
    let value = primary.unit.format(primary.value);
    let disk_temp = super::disk_temperature::overall(&r.diagnostics.disk_temperatures);
    let temp = if r.kind == Kind::Disk {
        disk_temp.as_deref()
    } else {
        detail(r, "Температура").filter(|t| *t != "—")
    };
    let watts = [
        ("gpu-power", ""),
        ("cpu-0-power", ""),
        ("gpu-gfx-power", " GFX"),
        ("gpu-chip-power", " ASIC"),
        ("gpu-reported-watts", " GPU"),
    ]
    .into_iter()
    .find_map(|(k, scope)| {
        let v = &r.diagnostics.get(k)?.series;
        Some(format!(
            "{}{scope}",
            v.unit.format(Some(v.value.filter(|v| v.is_finite())?))
        ))
    });
    let usage = || temp.map_or_else(|| value.clone(), |t| format!("{value} · {t}"));
    match r.kind {
        Kind::Battery => {
            let state = detail(r, "Предупреждение").or_else(|| detail(r, "Состояние"));
            (
                state.map_or(value.clone(), |s| format!("{value} · {s}")),
                metric(r, "power"),
            )
        }
        Kind::Cpu => (
            detail(r, "Частота").map_or_else(|| value.clone(), |freq| format!("{value} · {freq}")),
            [temp.map(str::to_owned), watts.clone()]
                .into_iter()
                .flatten()
                .reduce(|a, b| format!("{a} · {b}")),
        ),
        Kind::Memory => {
            let text = match (primary.value, primary.limit) {
                (Some(used), Some(cap)) if cap > 0.0 => format!(
                    "{} / {} ({:.0} %)",
                    Unit::Bytes.format(Some(used)),
                    Unit::Bytes.format(Some(cap)),
                    used / cap * 100.0
                ),
                _ => value,
            };
            (text, None)
        }
        Kind::Disk => {
            let media = [detail(r, "Тип"), detail(r, "Ёмкость")]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · ");
            if media.is_empty() {
                (usage(), None)
            } else {
                (media, Some(usage()))
            }
        }
        Kind::Network => {
            let traffic = format!(
                "↑ {}   ↓ {}",
                metric(r, "send").unwrap_or_else(|| "—".into()),
                metric(r, "receive").unwrap_or_else(|| "—".into())
            );
            if detail(r, "Состояние") == Some("Отключено") {
                ("Отключено".into(), None)
            } else {
                (traffic, None)
            }
        }
        Kind::Gpu | Kind::Npu => {
            let utilization = if let Some(w) = watts {
                format!("{} · {w}", usage())
            } else {
                usage()
            };
            if r.model.is_empty() {
                (utilization, None)
            } else {
                (r.model.clone(), Some(utilization))
            }
        }
    }
}

fn text_line(
    ui: &Ui,
    text: &str,
    font: FontId,
    color: Color32,
    left: f32,
    right: f32,
    center_y: f32,
) {
    if right <= left {
        return;
    }
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(right - left);
    let galley = ui.fonts(|f| f.layout_job(job));
    let top = center_y - galley.size().y * 0.5;
    ui.painter().galley(egui::pos2(left, top), galley, color);
}

pub(super) struct SidebarConfig<'a> {
    pub workspace: &'a mut PerformanceWorkspace,
    pub activity: &'a DeviceActivityTracker,
    pub show_hidden: &'a mut bool,
    pub show_dashboard: bool,
    pub search_active: bool,
    pub recording: bool,
    pub dashboard_summary: String,
}

pub(super) struct Cards<'a> {
    pub resources: &'a [&'a Resource],
    pub history: &'a Histories,
    pub at: Instant,
    pub seconds: u32,
    pub mini_graphs: bool,
}

fn paint_dashboard_icon(ui: &Ui, rect: Rect, color: Color32) {
    let gap = 2.5;
    let w = (rect.width() - gap) * 0.5;
    let h = (rect.height() - gap) * 0.5;
    for (cx, cy) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
        let cell = Rect::from_min_size(
            egui::pos2(rect.left() + cx * (w + gap), rect.top() + cy * (h + gap)),
            Vec2::new(w, h),
        );
        ui.painter().rect_filled(cell, 2.0, color);
    }
}

fn handle_card_keys(
    ui: &mut Ui,
    response: &egui::Response,
    order: &[String],
    index: usize,
    selected: &mut String,
) {
    if response.has_focus()
        && !egui::Popup::is_any_open(ui.ctx())
        && ui.memory(|m| m.is_above_modal_layer(ui.layer_id()))
    {
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                response.id,
                egui::EventFilter {
                    vertical_arrows: true,
                    ..Default::default()
                },
            )
        });
        let target = ui.input_mut(|i| {
            if i.consume_key(Modifiers::NONE, Key::ArrowDown) {
                Some((index + 1).min(order.len().saturating_sub(1)))
            } else if i.consume_key(Modifiers::NONE, Key::ArrowUp) {
                Some(index.saturating_sub(1))
            } else if i.consume_key(Modifiers::NONE, Key::Home) {
                Some(0)
            } else if i.consume_key(Modifiers::NONE, Key::End) {
                Some(order.len().saturating_sub(1))
            } else {
                None
            }
        });
        if let Some(n) = target
            && let Some(key) = order.get(n)
        {
            selected.clone_from(key);
            ui.memory_mut(|m| m.request_focus(ui.make_persistent_id(("resource-card", key))));
        }
        if response.gained_focus() {
            response.scroll_to_me(None);
        }
    }
}

impl Cards<'_> {
    #[allow(clippy::too_many_arguments)]
    fn draw_device_card(
        &self,
        ui: &mut Ui,
        r: &Resource,
        nav_order: &[String],
        nav_index: usize,
        selected: &mut String,
        palette: tm_fluent::Palette,
        workspace: Option<&mut PerformanceWorkspace>,
        pinned: bool,
        muted: bool,
    ) {
        let (_, rect) = ui.allocate_space(Vec2::new(ui.available_width(), 68.));
        let response = ui.interact(
            rect,
            ui.make_persistent_id(("resource-card", &r.key)),
            Sense::click(),
        );
        response.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::WidgetType::SelectableLabel,
                ui.is_enabled(),
                *selected == r.key,
                &r.title,
            )
        });
        if response.clicked() {
            selected.clone_from(&r.key);
        }
        handle_card_keys(ui, &response, nav_order, nav_index, selected);
        if let Some(ws) = workspace
            && ws.mode == ExperienceMode::Expert
        {
            let key = r.key.clone();
            response.context_menu(|ui| {
                if ws.is_device_pinned(&key) {
                    if ui.button(tr("Открепить")).clicked() {
                        ws.toggle_device_pin(&key);
                        ui.close();
                    }
                } else if ui.button(tr("Закрепить сверху")).clicked() {
                    ws.toggle_device_pin(&key);
                    ui.close();
                }
                if ws.is_device_hidden(&key) {
                    if ui.button(tr("Вернуть в список")).clicked() {
                        ws.toggle_device_hidden(&key);
                        ui.close();
                    }
                } else if ui.button(tr("Скрыть из списка")).clicked() {
                    ws.toggle_device_hidden(&key);
                    ui.close();
                }
                ui.separator();
                ui.checkbox(
                    &mut ws.hide_inactive_devices,
                    tr("Скрывать неактивные устройства"),
                );
            });
        }
        if !ui.is_rect_visible(rect) {
            return;
        }
        let theme = Theme::for_ui(r.kind, ui);
        let chosen = *selected == r.key;
        let primary = if chosen {
            palette.on_selected
        } else if response.hovered() {
            palette.on_control
        } else if muted && !palette.contrast {
            palette.muted
        } else {
            palette.ink
        };
        if chosen || response.hovered() {
            ui.painter().rect_filled(
                rect,
                4.0,
                if chosen {
                    ui.visuals().selection.bg_fill
                } else {
                    ui.visuals().widgets.hovered.weak_bg_fill
                },
            );
        }
        if response.has_focus() {
            ui.painter().rect_stroke(
                rect.shrink(1.),
                4.,
                if palette.contrast {
                    Stroke::new(2.0_f32, primary)
                } else {
                    ui.visuals().selection.stroke
                },
                egui::StrokeKind::Inside,
            );
        }
        if chosen {
            ui.painter().rect_filled(
                Rect::from_center_size(
                    egui::pos2(rect.left() + 2.0, rect.center().y),
                    Vec2::new(3.0, 19.0),
                ),
                2.0,
                if palette.contrast {
                    palette.on_selected
                } else {
                    theme.line
                },
            );
        }
        let mut left = rect.left() + 10.0;
        if self.mini_graphs && !r.series.is_empty() {
            let preview_width = (rect.width() * 0.24).clamp(38.0, 75.0);
            let mini = Rect::from_center_size(
                egui::pos2(left + preview_width * 0.5, rect.center().y),
                Vec2::new(preview_width, 37.0),
            );
            let series: Vec<&Series> = if r.kind == Kind::Network {
                r.series.iter().take(2).collect()
            } else {
                vec![&r.series[0]]
            };
            chart_for(
                self.history,
                r,
                &series,
                self.at,
                self.seconds,
                theme,
                false,
            )
            .paint(ui, mini);
            left = mini.right() + 9.0;
        }
        let right = rect.right() - if pinned { 16.0 } else { 8.0 };
        let (caption, extra) = summary(r);
        let title_y = rect.center().y - if extra.is_some() { 19.0 } else { 10.0 };
        let secondary = if palette.contrast {
            primary
        } else {
            palette.muted
        };
        text_line(
            ui,
            &r.title,
            egui::TextStyle::Button.resolve(ui.style()),
            primary,
            left,
            right,
            title_y,
        );
        if pinned {
            ui.painter()
                .circle_filled(egui::pos2(rect.right() - 8.0, title_y), 2.5, theme.line);
        }
        text_line(
            ui,
            &caption,
            egui::TextStyle::Small.resolve(ui.style()),
            secondary,
            left,
            rect.right() - 8.0,
            title_y + 20.0,
        );
        if let Some(extra) = &extra {
            text_line(
                ui,
                extra,
                egui::TextStyle::Small.resolve(ui.style()),
                secondary,
                left,
                rect.right() - 8.0,
                title_y + 38.0,
            );
        }
        response.on_hover_ui(|ui| {
            ui.label(RichText::new(&r.title).strong());
            if !r.model.is_empty() && r.model != caption {
                ui.label(&r.model);
            }
            ui.label(&caption);
            if let Some(extra) = extra {
                ui.label(extra);
            }
        });
    }

    pub fn show(
        &self,
        ui: &mut Ui,
        width: f32,
        selected: &mut String,
        spacing: f32,
        sidebar: Option<&mut SidebarConfig<'_>>,
    ) {
        ui.allocate_ui_with_layout(
            Vec2::new(width, ui.available_height()),
            Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing.x = spacing;
                egui::Frame::new()
                    .inner_margin(egui::Margin {
                        left: 6,
                        right: 1,
                        top: 5,
                        bottom: 4,
                    })
                    .show(ui, |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt("perf_devices")
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing.y = 2.0;
                                let palette = tm_fluent::Palette::get(ui.ctx());
                                let Some(cfg) = sidebar else {
                                    let nav_order: Vec<String> =
                                        self.resources.iter().map(|r| r.key.clone()).collect();
                                    for (index, &r) in self.resources.iter().enumerate() {
                                        self.draw_device_card(
                                            ui, r, &nav_order, index, selected, palette, None,
                                            false, false,
                                        );
                                    }
                                    return;
                                };

                                let mut pinned = Vec::new();
                                for key in &cfg.workspace.pinned_devices {
                                    if !cfg.workspace.is_device_hidden(key)
                                        && let Some(&r) =
                                            self.resources.iter().find(|r| r.key == *key)
                                    {
                                        pinned.push(r);
                                    }
                                }
                                let mut primary = Vec::new();
                                let mut collapsed = Vec::new();
                                for &r in self.resources {
                                    if pinned.iter().any(|p| p.key == r.key) {
                                        continue;
                                    }
                                    let hidden = cfg.workspace.is_device_hidden(&r.key);
                                    let inactive = cfg.workspace.hide_inactive_devices
                                        && cfg.activity.is_inactive(r);
                                    if !cfg.search_active
                                        && *selected != r.key
                                        && (hidden || inactive)
                                    {
                                        collapsed.push(r);
                                    } else {
                                        primary.push(r);
                                    }
                                }

                                let mut nav_order = Vec::new();
                                if cfg.show_dashboard {
                                    nav_order.push(DASHBOARD_KEY.to_owned());
                                }
                                nav_order.extend(pinned.iter().map(|r| r.key.clone()));
                                nav_order.extend(primary.iter().map(|r| r.key.clone()));
                                if *cfg.show_hidden && !cfg.search_active {
                                    nav_order.extend(collapsed.iter().map(|r| r.key.clone()));
                                }

                                let mut nav_idx = 0usize;
                                if cfg.show_dashboard {
                                    let (_, rect) =
                                        ui.allocate_space(Vec2::new(ui.available_width(), 60.0));
                                    let response = ui.interact(
                                        rect,
                                        ui.make_persistent_id(("resource-card", DASHBOARD_KEY)),
                                        Sense::click(),
                                    );
                                    response.widget_info(|| {
                                        egui::WidgetInfo::selected(
                                            egui::WidgetType::SelectableLabel,
                                            ui.is_enabled(),
                                            *selected == DASHBOARD_KEY,
                                            tr("Сводка"),
                                        )
                                    });
                                    if response.clicked() {
                                        *selected = DASHBOARD_KEY.to_owned();
                                    }
                                    handle_card_keys(ui, &response, &nav_order, nav_idx, selected);
                                    nav_idx += 1;
                                    if ui.is_rect_visible(rect) {
                                        let chosen = *selected == DASHBOARD_KEY;
                                        let accent = if palette.contrast {
                                            palette.on_selected
                                        } else {
                                            Theme::for_ui(Kind::Cpu, ui).line
                                        };
                                        let primary_color = if chosen {
                                            palette.on_selected
                                        } else if response.hovered() {
                                            palette.on_control
                                        } else {
                                            palette.ink
                                        };
                                        if chosen || response.hovered() {
                                            ui.painter().rect_filled(
                                                rect,
                                                4.0,
                                                if chosen {
                                                    ui.visuals().selection.bg_fill
                                                } else {
                                                    ui.visuals().widgets.hovered.weak_bg_fill
                                                },
                                            );
                                        }
                                        if response.has_focus() {
                                            ui.painter().rect_stroke(
                                                rect.shrink(1.),
                                                4.,
                                                if palette.contrast {
                                                    Stroke::new(2.0_f32, primary_color)
                                                } else {
                                                    ui.visuals().selection.stroke
                                                },
                                                egui::StrokeKind::Inside,
                                            );
                                        }
                                        if chosen {
                                            ui.painter().rect_filled(
                                                Rect::from_center_size(
                                                    egui::pos2(rect.left() + 2.0, rect.center().y),
                                                    Vec2::new(3.0, 19.0),
                                                ),
                                                2.0,
                                                accent,
                                            );
                                        }
                                        let left = if self.mini_graphs {
                                            let preview_width =
                                                (rect.width() * 0.24).clamp(38.0, 75.0);
                                            let mini = Rect::from_center_size(
                                                egui::pos2(
                                                    rect.left() + 10.0 + preview_width * 0.5,
                                                    rect.center().y,
                                                ),
                                                Vec2::new(preview_width, 37.0),
                                            );
                                            let preview_fill = if chosen {
                                                palette.surface.lerp_to_gamma(accent, 0.12)
                                            } else {
                                                palette.surface
                                            };
                                            let preview_stroke = if palette.contrast {
                                                Stroke::new(1.0_f32, primary_color)
                                            } else if chosen {
                                                Stroke::new(1.0_f32, accent.gamma_multiply(0.55))
                                            } else {
                                                Stroke::new(1.0_f32, palette.border)
                                            };
                                            ui.painter().rect(
                                                mini,
                                                4.0,
                                                preview_fill,
                                                preview_stroke,
                                                egui::StrokeKind::Inside,
                                            );
                                            let icon = Rect::from_center_size(
                                                mini.center(),
                                                Vec2::splat(18.0),
                                            );
                                            paint_dashboard_icon(ui, icon, accent);
                                            mini.right() + 9.0
                                        } else {
                                            let icon = Rect::from_center_size(
                                                egui::pos2(rect.left() + 19.0, rect.center().y),
                                                Vec2::splat(18.0),
                                            );
                                            paint_dashboard_icon(ui, icon, accent);
                                            icon.right() + 10.0
                                        };
                                        let right = rect.right() - 8.0;
                                        let title_y = rect.center().y - 10.0;
                                        text_line(
                                            ui,
                                            tr("Сводка"),
                                            egui::TextStyle::Button.resolve(ui.style()),
                                            primary_color,
                                            left,
                                            right,
                                            title_y,
                                        );
                                        if cfg.recording {
                                            ui.painter().circle_filled(
                                                egui::pos2(rect.right() - 10.0, title_y),
                                                3.5,
                                                ui.visuals().error_fg_color,
                                            );
                                        }
                                        let secondary = if palette.contrast {
                                            primary_color
                                        } else {
                                            palette.muted
                                        };
                                        let sub = if cfg.dashboard_summary.is_empty() {
                                            tr("Общая панель датчиков")
                                        } else {
                                            cfg.dashboard_summary.as_str()
                                        };
                                        text_line(
                                            ui,
                                            sub,
                                            egui::TextStyle::Small.resolve(ui.style()),
                                            secondary,
                                            left,
                                            right,
                                            title_y + 20.0,
                                        );
                                    }
                                    ui.add_space(2.0);
                                    ui.separator();
                                    ui.add_space(2.0);
                                }

                                for &r in &pinned {
                                    self.draw_device_card(
                                        ui,
                                        r,
                                        &nav_order,
                                        nav_idx,
                                        selected,
                                        palette,
                                        Some(cfg.workspace),
                                        true,
                                        false,
                                    );
                                    nav_idx += 1;
                                }
                                for &r in &primary {
                                    self.draw_device_card(
                                        ui,
                                        r,
                                        &nav_order,
                                        nav_idx,
                                        selected,
                                        palette,
                                        Some(cfg.workspace),
                                        false,
                                        false,
                                    );
                                    nav_idx += 1;
                                }
                                if !cfg.search_active && !collapsed.is_empty() {
                                    ui.add_space(4.0);
                                    let count = collapsed.len().to_string();
                                    let expanded = *cfg.show_hidden;
                                    let toggle_text = if expanded {
                                        fmt_tr("Скрыть неактивные ({0})", &[count])
                                    } else {
                                        fmt_tr("Показать ещё ({0})", &[count])
                                    };
                                    let (_, row_rect) =
                                        ui.allocate_space(Vec2::new(ui.available_width(), 28.0));
                                    let toggle_resp = ui.interact(
                                        row_rect,
                                        ui.make_persistent_id("perf-sidebar-toggle-inactive"),
                                        Sense::click(),
                                    );
                                    toggle_resp.widget_info(|| {
                                        egui::WidgetInfo::labeled(
                                            egui::WidgetType::Button,
                                            ui.is_enabled(),
                                            &toggle_text,
                                        )
                                    });
                                    if toggle_resp.clicked() {
                                        *cfg.show_hidden = !*cfg.show_hidden;
                                    }
                                    if ui.is_rect_visible(row_rect) {
                                        if toggle_resp.hovered() {
                                            ui.painter().rect_filled(
                                                row_rect,
                                                4.0,
                                                ui.visuals().widgets.hovered.weak_bg_fill,
                                            );
                                        }
                                        let color = if toggle_resp.hovered() {
                                            palette.on_control
                                        } else {
                                            palette.muted
                                        };
                                        let cx = row_rect.left() + 14.0;
                                        let cy = row_rect.center().y;
                                        let pts = if expanded {
                                            vec![
                                                egui::pos2(cx - 3.5, cy - 1.5),
                                                egui::pos2(cx + 3.5, cy - 1.5),
                                                egui::pos2(cx, cy + 2.5),
                                            ]
                                        } else {
                                            vec![
                                                egui::pos2(cx - 1.5, cy - 3.5),
                                                egui::pos2(cx + 2.5, cy),
                                                egui::pos2(cx - 1.5, cy + 3.5),
                                            ]
                                        };
                                        ui.painter().add(egui::Shape::convex_polygon(
                                            pts,
                                            color,
                                            Stroke::NONE,
                                        ));
                                        text_line(
                                            ui,
                                            &toggle_text,
                                            egui::TextStyle::Small.resolve(ui.style()),
                                            color,
                                            row_rect.left() + 24.0,
                                            row_rect.right() - 8.0,
                                            row_rect.center().y,
                                        );
                                    }
                                    if *cfg.show_hidden {
                                        for &r in &collapsed {
                                            self.draw_device_card(
                                                ui,
                                                r,
                                                &nav_order,
                                                nav_idx,
                                                selected,
                                                palette,
                                                Some(cfg.workspace),
                                                false,
                                                true,
                                            );
                                            nav_idx += 1;
                                        }
                                    }
                                }
                            });
                    });
            },
        );
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::performance::{DEFAULT_DEVICE_WIDTH, Performance};
    use eframe::egui::{Context, Event, PointerButton, Pos2};
    use tm_windows::performance::Snapshot;

    pub(in crate::performance) fn fixture() -> Performance {
        let mut p = Performance::default();
        p.ingest(Snapshot {
            paging: Default::default(),
            at: Instant::now(),
            cpu_percent: Some(45.0),
            memory_percent: None,
            disk_percent: None,
            network_percent: None,
            accelerators: Default::default(),
            resources: vec![Resource {
                diagnostics: Default::default(),
                disk_index: None,
                key: "cpu".into(),
                title: "ЦП".into(),
                model: "Тестовый процессор".into(),
                kind: Kind::Cpu,
                series: vec![Series {
                    key: "total".into(),
                    label: "Использование".into(),
                    unit: Unit::Percent,
                    value: Some(45.0),
                    limit: Some(100.0),
                }],
                details: vec![],
                composition: vec![],
            }],
        });
        p
    }
    #[test]
    fn device_cards_show_memory_capacity_and_disk_type_alongside_usage() {
        let mut r = fixture().latest.unwrap().resources.remove(0);
        r.kind = Kind::Memory;
        r.series[0].unit = Unit::Bytes;
        r.series[0].value = Some(8.0 * 1024_f64.powi(3));
        r.series[0].limit = Some(32.0 * 1024_f64.powi(3));
        let (capacity, _) = summary(&r);
        assert_eq!(capacity, "8,0 ГиБ / 32,0 ГиБ (25 %)");
        r.kind = Kind::Disk;
        r.series[0].unit = Unit::Percent;
        r.series[0].value = Some(65.0);
        r.details = vec![
            ("Тип".into(), "SSD (NVMe)".into()),
            ("Ёмкость".into(), "1.0 ТБ".into()),
        ];
        let (media, active) = summary(&r);
        assert_eq!(media, "SSD (NVMe) · 1.0 ТБ");
        assert_eq!(active.as_deref(), Some("65 %"));
        use tm_windows::performance::diagnostics::DiskTemperature;
        r.diagnostics.disk_temperatures.insert(
            0,
            DiskTemperature {
                celsius: 47,
                source: "disk",
            },
        );
        r.diagnostics.disk_temperatures.insert(
            2,
            DiskTemperature {
                celsius: 54,
                source: "disk",
            },
        );
        assert_eq!(summary(&r).1.as_deref(), Some("65 % · 47 °C"));
        r.diagnostics.disk_temperatures.remove(&0);
        assert_eq!(summary(&r).1.as_deref(), Some("65 %"));
        r.kind = Kind::Cpu;
        r.details
            .push(("Термозона ACPI · THRM".into(), "52.0 °C".into()));
        assert_eq!(summary(&r).1, None);
    }
    fn frame(
        p: &mut Performance,
        ctx: &Context,
        width: f32,
        time: f64,
        events: Vec<Event>,
    ) -> Option<Rect> {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 700.))),
            events,
            time: Some(time),
            ..Default::default()
        };
        let mut handle = None;
        let _ = ctx.run(input, |ctx| {
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(ctx, |ui| p.show(ui));
            handle = ctx.read_response(egui::Id::new(DIVIDER)).map(|r| r.rect);
        });
        handle
    }
    fn mouse(pos: Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }
    #[test]
    fn long_names_use_a_measured_ellipsis_and_chart_height_tracks_the_visible_viewport() {
        let mut p = fixture();
        let name = "Подключение по локальной сети через виртуальный адаптер Ethernet";
        let mut net = p.latest.as_ref().unwrap().resources[0].clone();
        net.key = "net-1".into();
        net.title = name.into();
        net.kind = Kind::Network;
        p.latest.as_mut().unwrap().resources.push(net);
        let ctx = Context::default();
        let label = |p: &mut Performance, h: f32| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1100., h))),
                ..Default::default()
            };
            let rendered = ctx.run(input, |ctx| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ctx, |ui| p.show(ui));
            });
            let mut graph = None;
            let mut elided = None;
            let border = Theme::for_resource(Kind::Cpu, ctx.style().visuals.dark_mode).border;
            for shape in rendered.shapes {
                match shape.shape {
                    egui::Shape::Rect(r) if r.stroke.color == border && r.rect.width() > 200. => {
                        graph = Some(r.rect);
                    }
                    egui::Shape::Text(t) if t.galley.job.text == name => {
                        elided = Some(t.galley.elided);
                    }
                    _ => {}
                }
            }
            (
                elided.unwrap(),
                graph.expect("CPU history should have an outline"),
            )
        };
        let (elided, short) = label(&mut p, 420.0);
        assert!(elided);
        let (_, tall) = label(&mut p, 980.0);
        assert!(
            tall.height() > short.height() + 400.0,
            "{tall:?} vs {short:?}"
        );
        assert!(short.bottom() <= 420.0 && tall.bottom() <= 980.0);
        assert!(short.right() <= 1100.0 && tall.right() <= 1100.0);
        p.set_preferred_device_width(720.0);
        let (elided, _) = label(&mut p, 640.0);
        assert!(!elided);
    }
    #[test]
    fn pointer_drag_resizes_the_device_pane_and_window_resizes_preserve_the_preference() {
        let mut p = fixture();
        let ctx = Context::default();
        let handle = frame(&mut p, &ctx, 1000.0, 0.0, vec![]).unwrap();
        let start = handle.center();
        let end = start + egui::vec2(108.0, 0.);
        frame(
            &mut p,
            &ctx,
            1000.,
            0.05,
            vec![Event::PointerMoved(start), mouse(start, true)],
        );
        frame(&mut p, &ctx, 1000., 0.10, vec![Event::PointerMoved(end)]);
        let live = frame(&mut p, &ctx, 1000., 0.14, vec![]).unwrap();
        assert!(
            (live.left() - handle.left() - 108.).abs() < 1.0,
            "{live:?} vs {handle:?}"
        );
        // A settings writer observing this API should save once when the drag is released.
        assert_eq!(p.preferred_device_width(), DEFAULT_DEVICE_WIDTH);
        frame(&mut p, &ctx, 1000., 0.20, vec![mouse(end, false)]);
        assert!((p.preferred_device_width() - DEFAULT_DEVICE_WIDTH - 108.).abs() < 1.0);
        let narrow = frame(&mut p, &ctx, 550., 0.25, vec![]).unwrap();
        assert!(narrow.left() < live.left());
        assert!(narrow.right() <= 550. - DETAIL_MIN + 0.5);
        frame(&mut p, &ctx, 430., 0.30, vec![]);
        let restored = frame(&mut p, &ctx, 1000., 0.40, vec![]).unwrap();
        assert_eq!(restored, live);
        let center = restored.center();
        for (i, pressed) in [true, false, true, false].into_iter().enumerate() {
            frame(
                &mut p,
                &ctx,
                1000.,
                0.8 + i as f64 * 0.04,
                vec![Event::PointerMoved(center), mouse(center, pressed)],
            );
        }
        assert_eq!(p.preferred_device_width(), DEFAULT_DEVICE_WIDTH);
        let key = |key| Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        frame(&mut p, &ctx, 1000.0, 1.20, vec![key(Key::ArrowRight)]);
        assert_eq!(p.preferred_device_width(), DEFAULT_DEVICE_WIDTH + 12.0);
        frame(&mut p, &ctx, 1000.0, 1.30, vec![key(Key::Home)]);
        assert_eq!(p.preferred_device_width(), DEFAULT_DEVICE_WIDTH);
    }
}
