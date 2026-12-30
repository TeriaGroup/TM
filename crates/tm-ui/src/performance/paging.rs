use super::{Histories, Theme, chart_for, help::Help, workspace::ExperienceMode};
use eframe::egui::{
    self, Align, Align2, Color32, Layout, Margin, Rect, RichText, Stroke, StrokeKind, Ui, Vec2,
};
use tm_windows::i18n::{fmt_tr, tr};
use tm_windows::performance::{
    Kind, Resource, Snapshot, Unit,
    paging::{IoStatus, PageFile, Paging},
};
mod processes;

#[derive(Default, Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub(super) enum Tab {
    #[default]
    Overview,
    Paging,
    Modules,
    Test,
    Diagnosis,
}
impl Tab {
    pub fn visible(self, graphs_only: bool, mode: ExperienceMode) -> Self {
        let expert_only = matches!(self, Self::Modules | Self::Test);
        if (graphs_only || mode == ExperienceMode::Basic) && expert_only {
            Self::Overview
        } else {
            self
        }
    }
}

#[derive(Default, Clone, Copy, Debug, Eq, PartialEq)]
enum Section {
    #[default]
    Overview,
    Processes,
    Files,
}

#[derive(Default)]
pub(super) struct View {
    pub tab: Tab,
    section: Section,
    guide_open: bool,
    system_io: Option<bool>,
    pub disk: Option<u32>,
    processes: processes::List,
}

fn bytes(n: Option<u64>) -> String {
    Unit::Bytes.format(n.map(|v| v as f64))
}
fn rate(n: Option<f64>) -> String {
    Unit::BytesPerSecond.format(n)
}
fn percent(used: u64, cap: u64) -> Option<f64> {
    (cap > 0).then(|| used as f64 / cap as f64)
}
fn share(used: u64, size: u64) -> String {
    let Some(p) = percent(used, size).map(|v| v * 100.) else {
        return "—".into();
    };
    if used > 0 && p < 0.1 {
        "< 0,1 %".into()
    } else if p > 0. && p < 10. {
        format!("{p:.1} %").replace('.', ",")
    } else {
        format!("{p:.0} %")
    }
}
fn disk_names(f: &PageFile) -> String {
    f.disks.as_ref().filter(|d| !d.is_empty()).map_or_else(
        || "—".into(),
        |d| {
            d.iter()
                .map(|n| fmt_tr("Диск {0}", &[n.to_string()]))
                .collect::<Vec<_>>()
                .join(", ")
        },
    )
}
fn status(p: &Paging) -> &'static str {
    let text = match &p.files {
        None => "Windows не вернула список файлов подкачки.",
        Some(f) if f.is_empty() => "Активных файлов подкачки нет.",
        _ => match p.io {
            IoStatus::Live => "По завершённым обращениям к файлам подкачки.",
            IoStatus::Waiting if p.service_io && p.publication_ms.is_none() => {
                "Ожидаем свежий замер подкачки от службы мониторинга TM."
            }
            IoStatus::Waiting => {
                "ETW ждёт привязки имени файла и полного интервала. До этого скорость неизвестна."
            }
            IoStatus::Partial => {
                "Скорость известна для части файлов. Она видна в их карточках; для общей скорости пока не хватает данных."
            }
            IoStatus::Unavailable if p.service_io => {
                "Служба мониторинга TM не предоставила актуальные данные об обмене с файлами подкачки."
            }
            IoStatus::Unavailable => {
                "Нет точных данных ETW. Их собирает служба из установщика TM 0.21 или новее, либо TM с правами администратора. Общий обмен страниц доступен отдельно."
            }
            IoStatus::Incomplete => {
                "Неполный интервал ETW: часть событий могла быть потеряна. Скорость не рассчитана."
            }
        },
    };
    tr(text)
}

fn verdict(p: &Paging, r: &Resource) -> (Color32, &'static str, String) {
    let available = r
        .details
        .iter()
        .find(|(k, v)| k == "Доступно" && v != "—")
        .map(|(_, v)| v.as_str());
    let totals = p.totals();
    let commit_pct = p
        .commit
        .zip(p.limit)
        .and_then(|(c, l)| percent(c, l))
        .unwrap_or(0.0);
    let pf_pct = totals.and_then(|(u, s)| percent(u, s)).unwrap_or(0.0);
    let active_io = p
        .rates()
        .is_some_and(|io| io.read > 256.0 * 1024.0 || io.write > 256.0 * 1024.0);

    if matches!(&p.files, Some(f) if f.is_empty()) {
        return (
            Color32::from_rgb(214, 158, 46),
            "Файл подкачки отключён",
            tr("Система работает только на ОЗУ. При нехватке памяти приложения могут завершаться с ошибкой.").to_owned(),
        );
    }
    if commit_pct >= 0.90 || pf_pct >= 0.85 {
        return (
            Color32::from_rgb(220, 92, 84),
            "Высокая нагрузка · Мало запаса памяти",
            tr("Память почти исчерпана. Закройте ненужные тяжёлые приложения или проверьте список ниже.").to_owned(),
        );
    }
    if active_io || pf_pct >= 0.50 || commit_pct >= 0.78 {
        let detail = if active_io {
            tr(
                "Сейчас идёт заметный обмен с файлом подкачки — проверьте вкладку «Приложения» ниже.",
            )
        } else {
            tr(
                "Часть данных активно хранится в файле подкачки. При открытии свёрнутых программ возможны краткие паузы.",
            )
        };
        return (
            Color32::from_rgb(214, 158, 46),
            "Активный обмен с диском",
            detail.to_owned(),
        );
    }
    let msg = if let Some(avail) = available {
        fmt_tr(
            "Свободной оперативной памяти сейчас {0}. Файл подкачки работает как спокойный резерв и не тормозит систему.",
            &[avail.to_owned()],
        )
    } else {
        tr("Памяти достаточно. Файл подкачки используется как резерв для редко нужных данных.")
            .to_owned()
    };
    (
        Color32::from_rgb(76, 178, 122),
        "Норма · Памяти достаточно",
        msg,
    )
}

fn paint_progress_bar(
    ui: &Ui,
    track: Rect,
    fraction: f64,
    fill_color: Color32,
    track_color: Color32,
    border_color: Option<Color32>,
    peak_fraction: Option<f64>,
) {
    ui.painter().rect_filled(track, 3.0, track_color);
    let frac = fraction.clamp(0.0, 1.0) as f32;
    if frac > 0.0 {
        let w = (track.width() * frac)
            .max(1.0 / ui.ctx().pixels_per_point())
            .min(track.width());
        let fill = Rect::from_min_size(track.min, Vec2::new(w, track.height()));
        ui.painter()
            .with_clip_rect(fill)
            .rect_filled(track, 3.0, fill_color);
    }
    if let Some(peak) = peak_fraction.filter(|v| *v > 0.005) {
        let px = track.left() + track.width() * peak.clamp(0.0, 1.0) as f32;
        ui.painter().vline(
            px,
            track.y_range(),
            Stroke::new(1.5_f32, fill_color.gamma_multiply(0.85)),
        );
    }
    if let Some(border) = border_color {
        ui.painter()
            .rect_stroke(track, 3.0, Stroke::new(1.0_f32, border), StrokeKind::Inside);
    }
}

fn draw_beginner_diagram(ui: &mut Ui, palette: tm_fluent::Palette, theme: Theme) {
    let accent = if palette.contrast {
        palette.ink
    } else {
        theme.line
    };
    let warn = if palette.contrast {
        palette.ink
    } else {
        ui.visuals().warn_fg_color
    };
    let ram_col = if palette.contrast {
        palette.ink
    } else {
        Color32::from_rgb(108, 162, 224)
    };
    let comp_col = if palette.contrast {
        palette.ink
    } else {
        Color32::from_rgb(76, 178, 166)
    };
    let disk_col = if palette.contrast {
        palette.muted
    } else {
        Color32::from_rgb(168, 128, 224)
    };
    let reserve_col = palette.muted;

    egui::Frame::new()
        .fill(if palette.contrast {
            palette.surface
        } else {
            palette.surface.lerp_to_gamma(accent, 0.04)
        })
        .stroke(Stroke::new(1.0_f32, palette.border))
        .corner_radius(6.0)
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.strong(tr("Где на самом деле лежит память программ"));
            ui.add_space(6.0);

            let steps = [
                (
                    ram_col,
                    "1. ОЗУ (активно)",
                    "Рабочий набор открытых программ",
                ),
                (
                    comp_col,
                    "2. Сжато в ОЗУ",
                    "Memory Compression · остаётся в ОЗУ",
                ),
                (
                    disk_col,
                    "3. Файл подкачки",
                    "На диск (pagefile.sys) идёт только остаток",
                ),
                (
                    reserve_col,
                    "4. Пустой резерв",
                    "Обещанный Commit без записи на диск",
                ),
            ];
            let width = ui.available_width();
            if width >= 740.0 {
                let total_h = 68.0;
                let (rect, _) =
                    ui.allocate_exact_size(Vec2::new(width, total_h), egui::Sense::hover());
                let arrow_w = 20.0;
                let box_w = ((rect.width() - arrow_w * 3.0) / 4.0).max(80.0);
                let title_font = egui::TextStyle::Body.resolve(ui.style());
                let sub_font = egui::TextStyle::Small.resolve(ui.style());
                for (idx, (color, title, sub)) in steps.into_iter().enumerate() {
                    let x = rect.left() + idx as f32 * (box_w + arrow_w);
                    let box_rect =
                        Rect::from_min_size(egui::pos2(x, rect.top()), Vec2::new(box_w, total_h));
                    ui.painter().rect(
                        box_rect,
                        6.0,
                        palette.surface,
                        Stroke::new(1.0_f32, palette.border),
                        StrokeKind::Inside,
                    );
                    ui.painter().rect_filled(
                        Rect::from_min_size(box_rect.min, Vec2::new(box_w, 3.0)),
                        2.0,
                        color,
                    );
                    let inner = box_rect.shrink2(Vec2::new(9.0, 8.0));
                    let mut tj = egui::text::LayoutJob::simple(
                        tr(title).to_owned(),
                        title_font.clone(),
                        palette.ink,
                        inner.width(),
                    );
                    tj.wrap = egui::text::TextWrapping::truncate_at_width(inner.width());
                    let tg = ui.fonts(|f| f.layout_job(tj));
                    ui.painter()
                        .galley(egui::pos2(inner.left(), inner.top() + 2.0), tg, palette.ink);
                    let sg = ui.fonts(|f| {
                        f.layout(
                            tr(sub).to_owned(),
                            sub_font.clone(),
                            palette.muted,
                            inner.width(),
                        )
                    });
                    ui.painter().galley(
                        egui::pos2(inner.left(), inner.top() + 24.0),
                        sg,
                        palette.muted,
                    );
                    if idx < 3 {
                        let ax = box_rect.right() + arrow_w * 0.5;
                        ui.painter().text(
                            egui::pos2(ax, box_rect.center().y),
                            Align2::CENTER_CENTER,
                            "→",
                            egui::FontId::proportional(15.0),
                            palette.muted,
                        );
                    }
                }
            } else {
                for (color, title, sub) in steps {
                    ui.horizontal_wrapped(|ui| {
                        ui.colored_label(color, "●");
                        ui.strong(tr(title));
                        ui.weak("—");
                        ui.weak(tr(sub));
                    });
                }
            }
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(warn, "●");
                ui.label(
                    RichText::new(tr(
                        "Поэтому разница «Выделено − В ОЗУ» у браузеров бывает в несколько гигабайт, даже когда сам файл pagefile.sys занимает всего ~100 МБ.",
                    ))
                    .small()
                    .weak(),
                );
            });
        });
}

impl View {
    pub(super) fn observe(&mut self, s: &Snapshot) {
        self.processes.observe(s);
    }

    pub(super) fn open_disk(&mut self, disk: Option<u32>) {
        self.disk = disk;
        self.section = Section::Files;
        self.tab = Tab::Paging;
    }

    pub fn tabs(&mut self, ui: &mut Ui, p: &Paging, mode: ExperienceMode) {
        let expert = mode == ExperienceMode::Expert;
        if !expert && matches!(self.tab, Tab::Modules | Tab::Test) {
            self.tab = Tab::Overview;
        }
        ui.horizontal_wrapped(|ui| {
            for (value, name, needs_expert) in [
                (Tab::Overview, "Обзор", false),
                (Tab::Paging, "Файл подкачки", false),
                (Tab::Diagnosis, "Диагностика", false),
                (Tab::Modules, "Модули", true),
                (Tab::Test, "Тесты производительности", true),
            ] {
                if expert || !needs_expert {
                    tm_fluent::tab(ui, &mut self.tab, value, tr(name));
                }
            }
            if self.tab == Tab::Paging
                && let Some((used, total)) = p.totals().filter(|(_, n)| *n > 0)
            {
                ui.label(
                    RichText::new(fmt_tr(
                        "{0} из {1}",
                        &[bytes(Some(used)), bytes(Some(total))],
                    ))
                    .small()
                    .weak(),
                );
            }
        });
        ui.separator();
    }

    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ui: &mut Ui,
        s: &Snapshot,
        r: &Resource,
        history: &Histories,
        span: u32,
        grid: bool,
        summary: bool,
        help: &mut Help,
        selected: &mut String,
        mode: ExperienceMode,
    ) {
        let p = &s.paging;
        let expert = mode == ExperienceMode::Expert;
        let theme = Theme::for_ui(Kind::Memory, ui);
        let palette = tm_fluent::Palette::get(ui.ctx());
        let totals = p.totals();

        let chart = |ui: &mut Ui, keys: &[&str], h| {
            let series: Vec<_> = keys
                .iter()
                .filter_map(|k| r.series.iter().find(|m| m.key == *k))
                .collect();
            if !series.is_empty() {
                chart_for(history, r, &series, s.at, span, theme, grid).show(ui, h);
            }
        };

        if summary {
            if totals.is_some_and(|(_, cap)| cap > 0) {
                chart(ui, &["pf-used"], 68.);
            }
            ui.add_space(6.);
            self.show_io_chart_inline(ui, p, r, history, s, span, &chart);
            return;
        }

        let distinct_apps_count = self.processes.distinct_app_count(p);

        // Top sub-navigation bar
        let _ = expert;
        ui.horizontal_wrapped(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button(tr("Разобрать всплеск")).clicked() {
                    self.tab = Tab::Diagnosis;
                }
                crate::appearance::copy_button(
                    ui,
                    "paging-report",
                    tr("Копировать сводку"),
                    || report(s, r),
                );
                if ui
                    .selectable_label(self.guide_open, tr("? Как это работает"))
                    .on_hover_text(tr(
                        "Показать или скрыть наглядную схему работы файла подкачки",
                    ))
                    .clicked()
                {
                    self.guide_open = !self.guide_open;
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    tm_fluent::tab(
                        ui,
                        &mut self.section,
                        Section::Overview,
                        tr("Обзор и приложения"),
                    );
                    tm_fluent::tab(
                        ui,
                        &mut self.section,
                        Section::Processes,
                        &fmt_tr("Приложения ({0})", &[distinct_apps_count.to_string()]),
                    );
                    tm_fluent::tab(ui, &mut self.section, Section::Files, tr("Файлы и лимиты"));
                });
            });
        });
        ui.add_space(6.0);

        match self.section {
            Section::Processes => {
                self.processes.show(ui, p, s.at, mode);
            }
            Section::Files => {
                self.show_files_section(ui, s, r, p, totals, help, selected, mode, palette, theme);
            }
            Section::Overview => {
                // 1. Hero Health Verdict Card
                let (v_color, v_title, v_desc) = verdict(p, r);
                let v_ink = if palette.contrast {
                    palette.ink
                } else {
                    v_color
                };
                let hero_resp = egui::Frame::new()
                    .fill(if palette.contrast {
                        palette.surface
                    } else {
                        palette.surface.lerp_to_gamma(v_color, 0.065)
                    })
                    .stroke(Stroke::new(1.0_f32, palette.border))
                    .corner_radius(6.0)
                    .inner_margin(Margin::symmetric(14, 10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            ui.colored_label(v_ink, "●");
                            ui.label(RichText::new(tr(v_title)).strong().size(15.0));
                        });
                        ui.add_space(2.0);
                        ui.label(RichText::new(v_desc).small().color(palette.muted));
                    });
                let bar = Rect::from_min_size(
                    egui::pos2(
                        hero_resp.response.rect.left(),
                        hero_resp.response.rect.top() + 6.0,
                    ),
                    Vec2::new(3.0, (hero_resp.response.rect.height() - 12.0).max(8.0)),
                );
                ui.painter().rect_filled(bar, 1.5, v_ink);

                // 2. Optional Visual Beginner Flow Diagram
                if self.guide_open {
                    ui.add_space(8.0);
                    draw_beginner_diagram(ui, palette, theme);
                }

                ui.add_space(8.0);

                // 3. 4-Card Uniform KPI Strip (zero contradiction between disk, compressed RAM, ETW, commit)
                self.show_kpi_strip(ui, s, r, p, totals, help, palette, theme);

                ui.add_space(8.0);

                // 3b. Dedicated Exact Split Card: Compressed RAM vs Pagefile on disk vs Commit Reserve
                draw_compression_vs_pagefile_card(ui, r, p, totals, palette);

                ui.add_space(8.0);

                // 4. Embedded Top Apps in Pagefile / Outside RAM Card
                let mut open_all = false;
                self.processes
                    .show_top_preview(ui, p, s.at, 5, &mut open_all);
                if open_all {
                    self.section = Section::Processes;
                }

                ui.add_space(8.0);

                // 5. Side-by-Side Live Graphs
                let wide = ui.available_width() >= 760.0;
                if wide {
                    ui.columns(2, |cols| {
                        self.show_used_graph_card(&mut cols[0], totals, palette, &chart);
                        self.show_io_graph_card(
                            &mut cols[1],
                            p,
                            r,
                            history,
                            s,
                            span,
                            palette,
                            &chart,
                        );
                    });
                } else {
                    self.show_used_graph_card(ui, totals, palette, &chart);
                    ui.add_space(8.0);
                    self.show_io_graph_card(ui, p, r, history, s, span, palette, &chart);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn show_kpi_strip(
        &mut self,
        ui: &mut Ui,
        s: &Snapshot,
        r: &Resource,
        p: &Paging,
        totals: Option<(u64, u64)>,
        help: &mut Help,
        palette: tm_fluent::Palette,
        theme: Theme,
    ) {
        let width = ui.available_width();
        let cols = if width >= 860.0 {
            4
        } else if width >= 460.0 {
            2
        } else {
            1
        };
        let accent = if palette.contrast {
            palette.ink
        } else {
            theme.line
        };
        let comp_color = if palette.contrast {
            palette.ink
        } else {
            Color32::from_rgb(76, 178, 166)
        };
        let track_color = if palette.contrast {
            palette.surface
        } else {
            palette.border.gamma_multiply(0.38)
        };
        let border_opt = palette.contrast.then_some(palette.border);
        let warn_color = if palette.contrast {
            palette.ink
        } else {
            ui.visuals().warn_fg_color
        };
        let phys_ram_total = r
            .series
            .iter()
            .find(|m| m.key == "used")
            .and_then(|m| m.limit)
            .filter(|v| *v > 0.0);

        let mut render_card = |ui: &mut Ui, card: usize| {
            let resp = egui::Frame::new()
                .fill(palette.surface)
                .stroke(Stroke::new(1.0_f32, palette.border))
                .corner_radius(6.0)
                .inner_margin(Margin::symmetric(11, 9))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    match card {
                        0 => {
                            ui.label(RichText::new(tr("На диске (pagefile.sys)")).small().weak());
                            if let Some((used, size)) = totals.filter(|(_, n)| *n > 0) {
                                let frac = percent(used, size).unwrap_or(0.0);
                                ui.allocate_ui_with_layout(
                                    Vec2::new(ui.available_width(), 26.0),
                                    Layout::left_to_right(Align::BOTTOM),
                                    |ui| {
                                        ui.label(
                                            RichText::new(bytes(Some(used))).size(20.0).strong(),
                                        );
                                        ui.weak(format!("/ {}", bytes(Some(size))));
                                    },
                                );
                                ui.add_space(4.0);
                                let (track, bar) = ui.allocate_exact_size(
                                    Vec2::new(ui.available_width(), 6.0),
                                    egui::Sense::hover(),
                                );
                                bar.widget_info(|| {
                                    let mut info = egui::WidgetInfo::labeled(
                                        egui::WidgetType::ProgressIndicator,
                                        true,
                                        "Занято в файлах подкачки",
                                    );
                                    info.value = Some(frac * 100.0);
                                    info
                                });
                                paint_progress_bar(
                                    ui,
                                    track,
                                    frac,
                                    accent,
                                    track_color,
                                    border_opt,
                                    None,
                                );
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(fmt_tr(
                                        "{0} · Свободно {1}",
                                        &[share(used, size), bytes(size.checked_sub(used))],
                                    ))
                                    .small()
                                    .weak(),
                                );
                            } else {
                                ui.allocate_ui_with_layout(
                                    Vec2::new(ui.available_width(), 26.0),
                                    Layout::left_to_right(Align::BOTTOM),
                                    |ui| {
                                        ui.label(RichText::new("—").size(20.0).strong());
                                    },
                                );
                                ui.add_space(4.0);
                                let (track, _) = ui.allocate_exact_size(
                                    Vec2::new(ui.available_width(), 6.0),
                                    egui::Sense::hover(),
                                );
                                paint_progress_bar(
                                    ui,
                                    track,
                                    0.0,
                                    accent,
                                    track_color,
                                    border_opt,
                                    None,
                                );
                                ui.add_space(4.0);
                                ui.add(
                                    egui::Label::new(RichText::new(status(p)).small().weak())
                                        .truncate(),
                                );
                            }
                        }
                        1 => {
                            ui.label(RichText::new(tr("Сжато в ОЗУ")).small().weak());
                            let store = p.compression;
                            let comp = store.map(|c| c.ram_used).or(p.compressed_ram);
                            let frac = comp
                                .zip(phys_ram_total)
                                .map_or(0.0, |(c, t)| (c as f64 / t).clamp(0.0, 1.0));
                            ui.allocate_ui_with_layout(
                                Vec2::new(ui.available_width(), 26.0),
                                Layout::left_to_right(Align::BOTTOM),
                                |ui| {
                                    ui.label(RichText::new(bytes(comp)).size(20.0).strong());
                                    if let Some(st) = store.filter(|s| s.original_bytes > 0) {
                                        ui.weak(format!("← {}", bytes(Some(st.original_bytes))));
                                    }
                                },
                            );
                            ui.add_space(4.0);
                            let (track, _) = ui.allocate_exact_size(
                                Vec2::new(ui.available_width(), 6.0),
                                egui::Sense::hover(),
                            );
                            paint_progress_bar(
                                ui,
                                track,
                                frac,
                                comp_color,
                                track_color,
                                border_opt,
                                None,
                            );
                            ui.add_space(4.0);
                            let footer = if let Some(st) = store
                                && let Some(ratio) = st.ratio()
                            {
                                fmt_tr(
                                    "Сжатие {0}× · экономия {1}",
                                    &[
                                        format!("{ratio:.1}").replace('.', ","),
                                        bytes(Some(st.saved_ram())),
                                    ],
                                )
                            } else {
                                tr("Memory Compression · не на диске").to_owned()
                            };
                            ui.add(
                                egui::Label::new(RichText::new(footer).small().weak()).truncate(),
                            );
                        }
                        2 => {
                            ui.label(RichText::new(tr("Обмен pagefile сейчас")).small().weak());
                            let live = p.rates();
                            let sys_in = r
                                .series
                                .iter()
                                .find(|m| m.key == "pf-system-in")
                                .and_then(|m| m.value);
                            if let Some(io) = live {
                                let total_bps = io.read + io.write;
                                let bar_frac =
                                    (total_bps / (8.0 * 1024.0 * 1024.0)).clamp(0.0, 1.0);
                                let bar_color = if total_bps > 2.0 * 1024.0 * 1024.0 {
                                    warn_color
                                } else {
                                    accent
                                };
                                ui.allocate_ui_with_layout(
                                    Vec2::new(ui.available_width(), 26.0),
                                    Layout::left_to_right(Align::BOTTOM),
                                    |ui| {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(format!(
                                                    "↓ {}  ↑ {}",
                                                    rate(Some(io.read)),
                                                    rate(Some(io.write))
                                                ))
                                                .size(17.0)
                                                .strong(),
                                            )
                                            .truncate(),
                                        );
                                    },
                                );
                                ui.add_space(4.0);
                                let (track, _) = ui.allocate_exact_size(
                                    Vec2::new(ui.available_width(), 6.0),
                                    egui::Sense::hover(),
                                );
                                paint_progress_bar(
                                    ui,
                                    track,
                                    bar_frac,
                                    bar_color,
                                    track_color,
                                    border_opt,
                                    None,
                                );
                                ui.add_space(4.0);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(fmt_tr(
                                            "ETW · {0} оп/с · pagefile.sys",
                                            &[format!("{:.1}", io.read_ops + io.write_ops)
                                                .replace('.', ",")],
                                        ))
                                        .small()
                                        .weak(),
                                    )
                                    .truncate(),
                                );
                            } else {
                                ui.allocate_ui_with_layout(
                                    Vec2::new(ui.available_width(), 26.0),
                                    Layout::left_to_right(Align::BOTTOM),
                                    |ui| {
                                        ui.label(
                                            RichText::new(if p.io == IoStatus::Waiting {
                                                tr("Ожидание ETW")
                                            } else {
                                                "—"
                                            })
                                            .size(16.0)
                                            .strong(),
                                        );
                                    },
                                );
                                ui.add_space(4.0);
                                ui.allocate_exact_size(
                                    Vec2::new(ui.available_width(), 6.0),
                                    egui::Sense::hover(),
                                );
                                ui.add_space(4.0);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(fmt_tr(
                                            "Общий ввод (EXE/DLL): {0}",
                                            &[rate(sys_in)],
                                        ))
                                        .small()
                                        .weak(),
                                    )
                                    .truncate(),
                                );
                            }
                        }
                        _ => {
                            ui.label(RichText::new(tr("Лимит памяти (Commit)")).small().weak());
                            let frac = p
                                .commit
                                .zip(p.limit)
                                .and_then(|(c, l)| percent(c, l))
                                .unwrap_or(0.0);
                            ui.allocate_ui_with_layout(
                                Vec2::new(ui.available_width(), 26.0),
                                Layout::left_to_right(Align::BOTTOM),
                                |ui| {
                                    ui.label(RichText::new(bytes(p.commit)).size(20.0).strong());
                                    ui.weak(format!("/ {}", bytes(p.limit)));
                                },
                            );
                            ui.add_space(4.0);
                            let (track, _) = ui.allocate_exact_size(
                                Vec2::new(ui.available_width(), 6.0),
                                egui::Sense::hover(),
                            );
                            let bar_color = if frac >= 0.90 { warn_color } else { accent };
                            paint_progress_bar(
                                ui,
                                track,
                                frac,
                                bar_color,
                                track_color,
                                border_opt,
                                None,
                            );
                            ui.add_space(4.0);
                            let free = p.limit.zip(p.commit).and_then(|(l, c)| l.checked_sub(c));
                            ui.label(
                                RichText::new(fmt_tr(
                                    "{0} · Запас {1}",
                                    &[Unit::Percent.format(Some(frac * 100.0)), bytes(free)],
                                ))
                                .small()
                                .weak(),
                            );
                        }
                    }
                });
            if card == 0
                && let Some((used, _)) = totals
            {
                help.attach(
                    ui,
                    resp.response.rect,
                    "paging-bar",
                    Kind::Memory,
                    "Занято в файлах подкачки",
                    &bytes(Some(used)),
                    s,
                );
            }
        };

        let mut card_idx = 0usize;
        while card_idx < 4 {
            ui.columns(cols, |col_uis| {
                for col_ui in col_uis.iter_mut() {
                    if card_idx < 4 {
                        render_card(col_ui, card_idx);
                        card_idx += 1;
                    }
                }
            });
            if card_idx < 4 {
                ui.add_space(6.0);
            }
        }
    }

    fn show_used_graph_card(
        &self,
        ui: &mut Ui,
        totals: Option<(u64, u64)>,
        palette: tm_fluent::Palette,
        chart: &impl Fn(&mut Ui, &[&str], f32),
    ) {
        egui::Frame::new()
            .fill(palette.surface)
            .stroke(Stroke::new(1.0_f32, palette.border))
            .corner_radius(6.0)
            .inner_margin(Margin::symmetric(12, 9))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.strong(tr("Занято в файлах подкачки"));
                ui.add_space(4.0);
                if totals.is_some_and(|(_, cap)| cap > 0) {
                    chart(ui, &["pf-used"], 64.0);
                    ui.add_space(2.0);
                    ui.weak(tr(
                        "Резко растущий график указывает на нехватку оперативной памяти.",
                    ));
                } else {
                    ui.weak(tr("Активных файлов подкачки нет."));
                }
            });
    }

    #[allow(clippy::too_many_arguments)]
    fn show_io_graph_card(
        &mut self,
        ui: &mut Ui,
        p: &Paging,
        r: &Resource,
        history: &Histories,
        s: &Snapshot,
        span: u32,
        palette: tm_fluent::Palette,
        chart: &impl Fn(&mut Ui, &[&str], f32),
    ) {
        egui::Frame::new()
            .fill(palette.surface)
            .stroke(Stroke::new(1.0_f32, palette.border))
            .corner_radius(6.0)
            .inner_margin(Margin::symmetric(12, 9))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                self.show_io_chart_inline(ui, p, r, history, s, span, chart);
            });
    }

    #[allow(clippy::too_many_arguments)]
    fn show_io_chart_inline(
        &mut self,
        ui: &mut Ui,
        p: &Paging,
        r: &Resource,
        history: &Histories,
        s: &Snapshot,
        span: u32,
        chart: &impl Fn(&mut Ui, &[&str], f32),
    ) {
        let mut system_io = self.system_io.unwrap_or(p.rates().is_none());
        ui.horizontal_wrapped(|ui| {
            ui.strong(tr("Обмен страниц с диском"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .selectable_value(&mut system_io, true, tr("Весь обмен"))
                    .clicked()
                {
                    self.system_io = Some(true);
                }
                if ui
                    .selectable_value(&mut system_io, false, tr("Только pagefile.sys"))
                    .clicked()
                {
                    self.system_io = Some(false);
                }
            });
        });
        ui.add_space(4.0);
        let keys = if system_io {
            ["pf-system-in", "pf-system-out"]
        } else {
            ["pf-read", "pf-write"]
        };
        let has_history = keys.iter().any(|key| {
            history
                .get(&r.key)
                .and_then(|h| h.get(*key))
                .is_some_and(|points| {
                    points
                        .iter()
                        .rev()
                        .take_while(|(at, _)| {
                            s.at.saturating_duration_since(*at).as_secs_f64() <= f64::from(span)
                        })
                        .any(|(_, v)| v.is_some())
                })
        });
        if has_history {
            chart(ui, &keys, 64.0);
            ui.label(
                RichText::new(fmt_tr(
                    "Последние {0} с · сплошная — чтение, штриховая — запись",
                    &[span.to_string()],
                ))
                .small()
                .weak(),
            );
        } else {
            ui.label(
                RichText::new(if system_io {
                    tr("Нет показаний за интервал: нужен второй замер и доступные системные счётчики.")
                } else {
                    status(p)
                })
                .small()
                .weak(),
            );
        }
        if system_io {
            ui.label(
                RichText::new(tr(
                    "Общий обмен включает отображённые файлы, EXE и DLL. Это не скорость одного pagefile.sys.",
                ))
                .small()
                .weak(),
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn show_files_section(
        &mut self,
        ui: &mut Ui,
        s: &Snapshot,
        r: &Resource,
        p: &Paging,
        totals: Option<(u64, u64)>,
        help: &mut Help,
        selected: &mut String,
        mode: ExperienceMode,
        palette: tm_fluent::Palette,
        theme: Theme,
    ) {
        let expert = mode == ExperienceMode::Expert;
        let accent = if palette.contrast {
            palette.ink
        } else {
            theme.line
        };
        let track_color = if palette.contrast {
            palette.surface
        } else {
            palette.border.gamma_multiply(0.38)
        };
        let border_opt = palette.contrast.then_some(palette.border);

        if let Some(index) = self.disk {
            ui.horizontal_wrapped(|ui| {
                ui.label(fmt_tr("Расположение: диск {0}", &[index.to_string()]));
                if ui.button(tr("Все диски")).clicked() {
                    self.disk = None;
                }
            });
            ui.add_space(4.0);
        }

        ui.label(RichText::new(tr("Активные файлы")).strong());
        ui.add_space(4.0);
        if let Some(files) = &p.files {
            let mut shown = 0;
            for f in files.iter().filter(|f| {
                self.disk
                    .is_none_or(|d| f.disks.as_ref().is_some_and(|ds| ds.contains(&d)))
            }) {
                shown += 1;
                egui::Frame::new()
                    .fill(palette.surface)
                    .stroke(Stroke::new(1.0_f32, palette.border))
                    .corner_radius(6.0)
                    .inner_margin(Margin::symmetric(12, 10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(&f.path).strong().size(15.0));
                            if let Some(policy) = &f.policy {
                                ui.label(RichText::new(policy).small().weak());
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                crate::appearance::copy_button(
                                    ui,
                                    ("paging-path", &f.path),
                                    tr("Копировать путь"),
                                    || f.path.clone(),
                                );
                                for disk in f.disks.iter().flatten() {
                                    if let Some(target) =
                                        s.resources.iter().find(|r| r.disk_index == Some(*disk))
                                        && ui
                                            .button(fmt_tr("Открыть диск {0}", &[disk.to_string()]))
                                            .clicked()
                                    {
                                        selected.clone_from(&target.key);
                                    }
                                }
                            });
                        });
                        ui.add_space(4.0);
                        let frac = percent(f.used, f.size).unwrap_or(0.0);
                        let peak_frac = percent(f.peak, f.size);
                        ui.horizontal_wrapped(|ui| {
                            ui.strong(bytes(Some(f.used)));
                            ui.weak(fmt_tr(
                                "из {0} ({1}) · Пик: {2}",
                                &[
                                    bytes(Some(f.size)),
                                    share(f.used, f.size),
                                    bytes(Some(f.peak)),
                                ],
                            ));
                        });
                        let (track, _) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width(), 8.0),
                            egui::Sense::hover(),
                        );
                        paint_progress_bar(
                            ui,
                            track,
                            frac,
                            accent,
                            track_color,
                            border_opt,
                            peak_frac,
                        );
                        ui.add_space(6.0);
                        if expert {
                            rows(ui, help, s, ("file", &f.path), file_rows(f, p.page_size));
                        } else {
                            let basic = vec![
                                ("Размер файла", bytes(Some(f.size))),
                                ("Занято", bytes(Some(f.used))),
                                ("Свободно в файле", bytes(f.size.checked_sub(f.used))),
                                ("Размещение", disk_names(f)),
                                (
                                    "Настройка размера",
                                    f.policy.clone().unwrap_or_else(|| "—".into()),
                                ),
                            ];
                            rows(ui, help, s, ("file-basic", &f.path), basic);
                            egui::CollapsingHeader::new(tr("Технические подробности"))
                                .id_salt(("file-tech", &f.path))
                                .show(ui, |ui| {
                                    rows(
                                        ui,
                                        help,
                                        s,
                                        ("file-extra", &f.path),
                                        file_rows(f, p.page_size),
                                    );
                                });
                        }
                    });
                ui.add_space(6.0);
            }
            if shown == 0 {
                ui.label(
                    if self.disk.is_some()
                        && files
                            .iter()
                            .any(|f| f.disks.as_ref().is_none_or(|ds| ds.is_empty()))
                    {
                        tr("Windows не подтвердила расположение всех файлов. Откройте «Все диски».")
                    } else if self.disk.is_some() {
                        tr("На выбранном диске активный файл не найден.")
                    } else {
                        tr("Windows работает без активного файла подкачки.")
                    },
                );
            }
        } else {
            ui.label(tr("Данные о файлах недоступны."));
        }

        ui.add_space(6.0);
        egui::Frame::new()
            .fill(palette.surface)
            .stroke(Stroke::new(1.0_f32, palette.border))
            .corner_radius(6.0)
            .inner_margin(Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.strong(tr("Выделенная память и лимит"));
                ui.add_space(4.0);
                if let (Some(c), Some(l)) = (p.commit, p.limit)
                    && l > 0
                {
                    let frac = percent(c, l).unwrap_or(0.0);
                    let peak_frac = p.peak_commit.and_then(|pk| percent(pk, l));
                    ui.horizontal_wrapped(|ui| {
                        ui.strong(bytes(Some(c)));
                        ui.weak(fmt_tr("из {0} ({1})", &[bytes(Some(l)), share(c, l)]));
                    });
                    let (track, _) = ui.allocate_exact_size(
                        Vec2::new(ui.available_width(), 8.0),
                        egui::Sense::hover(),
                    );
                    paint_progress_bar(ui, track, frac, accent, track_color, border_opt, peak_frac);
                    ui.add_space(6.0);
                }
                rows(ui, help, s, "commit", commit_rows(p));
            });

        ui.add_space(8.0);
        egui::CollapsingHeader::new(tr("Как понять, что памяти не хватает?"))
            .id_salt("paging-pressure")
            .show(ui, |ui| {
                if let Some((_, v)) = r.details.iter().find(|(k, v)| k == "Доступно" && v != "—") {
                    ui.label(fmt_tr(
                        "Сейчас Windows может сразу предоставить {0} оперативной памяти.",
                        &[v.to_string()],
                    ));
                }
                if let (Some((used, _)), Some(io)) = (totals, p.rates())
                    && used > 0
                    && io.read == 0.
                    && io.write == 0.
                {
                    ui.label(tr(
                        "Файл подкачки занят, но за последний интервал обращений к нему не было.",
                    ));
                }
                ui.label(tr(
                    "Проверяйте вместе доступную ОЗУ, запас до лимита и длительное чтение из файла подкачки. Если доступной памяти мало и чтение совпадает с задержками диска, приложения могут ждать возврата страниц.",
                ));
                ui.label(tr(
                    "Короткий всплеск ввода страниц при запуске программы обычен: Windows загружает её код. Сам по себе большой файл подкачки не говорит о нехватке ОЗУ.",
                ));
            });
        egui::CollapsingHeader::new(tr("Что хранится в файле подкачки?"))
            .id_salt("paging-contents")
            .show(ui, |ui| {
                ui.label(tr(
                    "Это страницы памяти, а не папка с файлами. Здесь могут быть изменённые частные данные приложений и выгружаемые данные ядра. Чистые страницы EXE, DLL и отображённых файлов обычно можно прочитать из исходного файла.",
                ));
                ui.label(tr(
                    "Windows сообщает занятый объём, но не публикует перечень содержимого и распределение занятых байтов по процессам. Выгруженная из рабочего набора страница может ещё оставаться в ОЗУ.",
                ));
            });
    }
}

fn est_commit_reserve(p: &Paging, active_ram: Option<u64>, disk_used: u64) -> Option<u64> {
    let saved = p.compression.map_or(0, |s| s.saved_ram());
    let orig_comp = p
        .compression
        .map(|s| s.original_bytes)
        .or(p.compressed_ram)
        .unwrap_or(0);
    let sys_res = p
        .commit
        .zip(active_ram)
        .map(|(c, a)| c.saturating_sub(a.saturating_add(saved).saturating_add(disk_used)));
    let mut proc_non_res_sum = 0u64;
    let mut proc_counted = false;
    for proc_mem in &p.processes {
        if proc_mem.name.eq_ignore_ascii_case("Memory Compression") {
            continue;
        }
        if let (Some(c), Some(ws)) = (proc_mem.commit, proc_mem.private_ws) {
            proc_non_res_sum = proc_non_res_sum.saturating_add(c.saturating_sub(ws));
            proc_counted = true;
        }
    }
    let proc_res =
        proc_counted.then(|| proc_non_res_sum.saturating_sub(orig_comp.saturating_add(disk_used)));
    match (sys_res, proc_res) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }
}

fn draw_compression_vs_pagefile_card(
    ui: &mut Ui,
    r: &Resource,
    p: &Paging,
    totals: Option<(u64, u64)>,
    palette: tm_fluent::Palette,
) {
    let comp_color = if palette.contrast {
        palette.ink
    } else {
        Color32::from_rgb(76, 178, 166)
    };
    let pf_color = if palette.contrast {
        palette.muted
    } else {
        Color32::from_rgb(168, 128, 224)
    };
    let reserve_color = palette.muted;

    let store = p.compression;
    let orig_comp = store
        .map(|s| s.original_bytes)
        .or(p.compressed_ram)
        .unwrap_or(0);
    let disk_used = totals.map_or(0, |(u, _)| u);
    let offloaded_total = orig_comp.saturating_add(disk_used);
    let comp_pct = if offloaded_total > 0 {
        orig_comp as f64 / offloaded_total as f64 * 100.0
    } else {
        0.0
    };
    let disk_pct = if offloaded_total > 0 {
        disk_used as f64 / offloaded_total as f64 * 100.0
    } else {
        0.0
    };
    let active_ram = r
        .series
        .iter()
        .find(|m| m.key == "used")
        .and_then(|m| m.value)
        .map(|v| v.max(0.0) as u64);
    let est_reserve = est_commit_reserve(p, active_ram, disk_used);

    egui::Frame::new()
        .fill(palette.surface)
        .stroke(Stroke::new(1.0_f32, palette.border))
        .corner_radius(6.0)
        .inner_margin(Margin::symmetric(12, 9))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if offloaded_total > 0 {
                        ui.label(
                            RichText::new(fmt_tr(
                                "Всего выгружено из раб. наборов: {0}",
                                &[bytes(Some(offloaded_total))],
                            ))
                            .small()
                            .weak(),
                        );
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.strong(tr("Точное разделение: сжато в ОЗУ vs файл подкачки на диске"));
                    });
                });
            });
            ui.add_space(5.0);

            // Proportional 2-segment bar (Compressed RAM original vs Pagefile on disk)
            let (track, _) = ui.allocate_exact_size(
                Vec2::new(ui.available_width(), 10.0),
                egui::Sense::hover(),
            );
            let track_fill = if palette.contrast {
                palette.surface
            } else {
                palette.border.gamma_multiply(0.35)
            };
            ui.painter().rect(
                track,
                5.0,
                track_fill,
                if palette.contrast {
                    Stroke::new(1.0_f32, palette.border)
                } else {
                    Stroke::NONE
                },
                StrokeKind::Inside,
            );
            if offloaded_total > 0 {
                let comp_frac = (orig_comp as f64 / offloaded_total as f64).clamp(0.0, 1.0) as f32;
                let comp_w = (track.width() * comp_frac).round();
                if comp_w > 0.0 {
                    let r_comp = Rect::from_min_size(track.min, Vec2::new(comp_w, track.height()));
                    ui.painter()
                        .with_clip_rect(r_comp)
                        .rect_filled(track, 5.0, comp_color);
                }
                if disk_used > 0 {
                    let left = (track.left() + comp_w).min(track.right() - 3.0);
                    let w = (track.right() - left).max(3.0);
                    let r_pf =
                        Rect::from_min_size(egui::pos2(left, track.top()), Vec2::new(w, track.height()));
                    ui.painter()
                        .with_clip_rect(r_pf)
                        .rect_filled(track, 5.0, pf_color);
                }
            }

            ui.add_space(6.0);
            let cols = if ui.available_width() >= 640.0 { 3 } else { 1 };
            let draw_col = |ui: &mut Ui, idx: usize| match idx {
                0 => {
                    let resp = ui
                        .vertical(|ui| {
                            ui.horizontal(|ui| {
                                ui.colored_label(comp_color, "●");
                                ui.label(
                                    RichText::new(tr("Сжато в ОЗУ (Memory Compression)"))
                                        .small()
                                        .strong(),
                                );
                            });
                            let detail = if let Some(st) = store {
                                fmt_tr(
                                    "{0} исходных ({1}) → {2} в ОЗУ · экономия {3}",
                                    &[
                                        bytes(Some(st.original_bytes)),
                                        format!("{comp_pct:.0} %"),
                                        bytes(Some(st.ram_used)),
                                        bytes(Some(st.saved_ram())),
                                    ],
                                )
                            } else if p.compressed_ram.is_some() {
                                fmt_tr(
                                    "{0} в ОЗУ (остаётся в памяти)",
                                    &[bytes(p.compressed_ram)],
                                )
                            } else {
                                "—".to_owned()
                            };
                            ui.label(RichText::new(detail).small().weak());
                        })
                        .response;
                    resp.on_hover_text(tr(
                        "Источник: Windows Store Manager (NtQuerySystemInformation 109/22). Показывает объём сжатых страниц, который остаётся в ОЗУ и не записывается на диск.",
                    ));
                }
                1 => {
                    let resp = ui
                        .vertical(|ui| {
                            ui.horizontal(|ui| {
                                ui.colored_label(pf_color, "●");
                                ui.label(
                                    RichText::new(tr("В файле подкачки (pagefile.sys)"))
                                        .small()
                                        .strong(),
                                );
                            });
                            let detail = if totals.is_some() {
                                fmt_tr(
                                    "{0} на диске ({1} от выгруженного)",
                                    &[
                                        bytes(Some(disk_used)),
                                        format!("{disk_pct:.1} %").replace('.', ","),
                                    ],
                                )
                            } else {
                                "—".to_owned()
                            };
                            ui.label(RichText::new(detail).small().weak());
                        })
                        .response;
                    resp.on_hover_text(tr(
                        "Источник: EnumPageFilesW (точный занятый объём на диске). Скорость чтения и записи измеряется отдельно через ETW.",
                    ));
                }
                _ => {
                    let resp = ui
                        .vertical(|ui| {
                            ui.horizontal(|ui| {
                                ui.colored_label(reserve_color, "●");
                                ui.label(
                                    RichText::new(tr("Остальной Commit (пустой резерв)"))
                                        .small()
                                        .strong(),
                                );
                            });
                            let detail = if let Some(res) = est_reserve {
                                fmt_tr(
                                    "~{0} · обещано программам, 0 Б на диске",
                                    &[bytes(Some(res))],
                                )
                            } else {
                                "—".to_owned()
                            };
                            ui.label(RichText::new(detail).small().weak());
                        })
                        .response;
                    resp.on_hover_text(tr(
                        "Оценка (~): максимум из системного расчёта (Commit − ОЗУ − экономия сжатия − pagefile.sys) и суммы по процессам без Memory Compression ((Выделено − Частная ОЗУ) − сжатые исходные − pagefile.sys). Это обещанные, но не занятые страницы.",
                    ));
                }
            };
            if cols == 3 {
                ui.columns(3, |c| {
                    for (i, cu) in c.iter_mut().enumerate() {
                        draw_col(cu, i);
                    }
                });
            } else {
                for i in 0..3 {
                    draw_col(ui, i);
                }
            }
            ui.add_space(4.0);
            ui.label(
                RichText::new(tr(
                    "По каждому доступному процессу TM читает карту страниц (QueryWorkingSetEx): отделяет ОЗУ, выгруженные страницы (сжатые и pagefile.sys) и пустой резерв. Когда заполнены и сжатие, и pagefile.sys, их соотношение внутри выгруженного помечается знаком ~.",
                ))
                .small()
                .weak(),
            );
        });
}

fn file_rows(f: &PageFile, page_size: u64) -> Vec<(&'static str, String)> {
    vec![
        ("Размер файла", bytes(Some(f.size))),
        ("Занято", bytes(Some(f.used))),
        (
            "Занято страниц",
            f.used
                .checked_div(page_size)
                .map_or_else(|| "—".into(), |v| v.to_string()),
        ),
        ("Свободно в файле", bytes(f.size.checked_sub(f.used))),
        ("Пик использования", bytes(Some(f.peak))),
        ("Заполнение", share(f.used, f.size)),
        ("Размещение", disk_names(f)),
        (
            "Настройка размера",
            f.policy.clone().unwrap_or_else(|| "—".into()),
        ),
        ("Чтение из подкачки", rate(f.rate.map(|v| v.read))),
        ("Запись в подкачку", rate(f.rate.map(|v| v.write))),
        (
            "Запросы чтения / записи",
            f.rate.map_or_else(
                || "—".into(),
                |v| format!("{:.1} / {:.1} оп/с", v.read_ops, v.write_ops).replace('.', ","),
            ),
        ),
        (
            "Средний запрос",
            bytes(
                f.rate
                    .filter(|v| v.read_ops + v.write_ops > 0.)
                    .map(|v| ((v.read + v.write) / (v.read_ops + v.write_ops)).round() as u64),
            ),
        ),
    ]
}
fn commit_rows(p: &Paging) -> Vec<(&'static str, String)> {
    vec![
        (
            "Выделено",
            format!("{} / {}", bytes(p.commit), bytes(p.limit)),
        ),
        (
            "Использование лимита",
            Unit::Percent.format(
                p.commit
                    .zip(p.limit)
                    .and_then(|(u, l)| percent(u, l))
                    .map(|v| v * 100.),
            ),
        ),
        (
            "Запас до лимита",
            bytes(p.limit.zip(p.commit).and_then(|(l, c)| l.checked_sub(c))),
        ),
        ("Пик выделения", bytes(p.peak_commit)),
        (
            "Размер страницы",
            bytes((p.page_size > 0).then_some(p.page_size)),
        ),
    ]
}
fn rows(
    ui: &mut Ui,
    help: &mut Help,
    s: &Snapshot,
    id: impl std::hash::Hash,
    v: Vec<(&str, String)>,
) {
    egui::Grid::new(id)
        .num_columns(2)
        .max_col_width((ui.available_width() * 0.5 - 10.).max(60.))
        .spacing([15., 4.])
        .show(ui, |ui| {
            for (key, value) in v {
                let label =
                    ui.label(RichText::new(tm_windows::i18n::translate(key).into_owned()).weak());
                let cell = ui.label(&value);
                help.attach(
                    ui,
                    label.rect.union(cell.rect),
                    key,
                    Kind::Memory,
                    key,
                    &value,
                    s,
                );
                ui.end_row();
            }
        });
}
pub(super) fn report(s: &Snapshot, r: &Resource) -> String {
    let p = &s.paging;
    let mut lines = vec![
        "Виртуальная память · файл подкачки".to_owned(),
        status(p).into(),
    ];
    if let Some((used, size)) = p.totals() {
        lines.push(fmt_tr(
            "Все файлы: занято {0} из {1}, свободно {2}",
            &[
                bytes(Some(used)),
                bytes(Some(size)),
                bytes(size.checked_sub(used)),
            ],
        ));
    }
    if let Some(st) = p.compression {
        let ratio = st
            .ratio()
            .map_or_else(|| "—".to_owned(), |r| format!("{r:.1}×").replace('.', ","));
        lines.push(fmt_tr(
            "Сжато в ОЗУ (Memory Compression): исходных {0} → в ОЗУ {1} (сжатие {2}, экономия {3})",
            &[
                bytes(Some(st.original_bytes)),
                bytes(Some(st.ram_used)),
                ratio,
                bytes(Some(st.saved_ram())),
            ],
        ));
    } else if let Some(comp) = p.compressed_ram {
        lines.push(fmt_tr(
            "Сжато в ОЗУ (Memory Compression): {0}",
            &[bytes(Some(comp))],
        ));
    }
    for f in p.files.iter().flatten() {
        lines.push(f.path.clone());
        lines.extend(
            file_rows(f, p.page_size)
                .into_iter()
                .map(|(k, v)| format!("{k}\t{v}")),
        );
    }
    lines.extend(commit_rows(p).into_iter().map(|(k, v)| format!("{k}\t{v}")));
    lines.extend(
        r.series
            .iter()
            .filter(|v| v.key.starts_with("pf-"))
            .map(|m| format!("{}\t{}", m.label, m.unit.format(m.value))),
    );
    lines.push(
        "Процесс\tPID\tЧастная выделенная память\tЧастная ОЗУ\tЧтение подкачки\tЗапись подкачки"
            .into(),
    );
    lines.extend(p.processes.iter().map(|v| {
        format!(
            "{}\t{}\t{}\t{}\t{}\t{}",
            v.name,
            v.key.pid,
            bytes(v.commit),
            bytes(v.private_ws),
            rate(v.page_io.map(|r| r.read)),
            rate(v.page_io.map(|r| r.write))
        )
    }));
    lines.join("\r\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Context, Event, Key, Modifiers, RawInput};
    #[test]
    fn nonempty_paging_usage_never_reads_as_zero() {
        assert_eq!(share(0, 10000), "0 %");
        assert_eq!(share(1, 10000), "< 0,1 %");
        assert_eq!(share(72, 27648), "0,3 %");
        assert_eq!(share(0, 0), "—");
    }
    #[test]
    fn paging_tab_is_reachable_from_the_keyboard_even_without_inventory() {
        let ctx = Context::default();
        let p = Paging::default();
        let mut v = View::default();
        let frame = |v: &mut View, t, events| {
            let _ = ctx.run(
                RawInput {
                    time: Some(t),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default()
                        .show(ctx, |ui| v.tabs(ui, &p, ExperienceMode::Expert));
                },
            );
        };
        let press = |key, shift| Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers {
                shift,
                ..Default::default()
            },
        };
        frame(&mut v, 0., vec![]);
        frame(&mut v, 0.1, vec![press(Key::Tab, false)]);
        frame(&mut v, 0.2, vec![press(Key::Tab, false)]);
        frame(&mut v, 0.3, vec![press(Key::Enter, false)]);
        assert_eq!(v.tab, Tab::Paging);
        frame(&mut v, 0.4, vec![press(Key::Tab, true)]);
        frame(&mut v, 0.5, vec![press(Key::Enter, false)]);
        assert_eq!(v.tab, Tab::Overview);
        assert_ne!(
            status(&p),
            status(&Paging {
                files: Some(vec![]),
                ..Default::default()
            })
        );
    }

    #[test]
    fn est_commit_reserve_handles_light_load_and_excludes_memory_compression() {
        use tm_windows::performance::paging::{CompressionStore, ProcessMemory};
        let gib = 1024u64 * 1024 * 1024;
        let p = Paging {
            commit: Some(20 * gib),
            compression: Some(CompressionStore {
                ram_used: 2 * gib,
                original_bytes: 6 * gib,
                compressed_bytes: 2 * gib,
                unique_original_bytes: 5 * gib,
            }),
            processes: vec![
                ProcessMemory {
                    name: "browser.exe".into(),
                    key: tm_core::ProcessKey {
                        pid: 100,
                        created_at: Some(1),
                    },
                    commit: Some(14 * gib),
                    private_ws: Some(4 * gib),
                    page_io: None,
                    breakdown: None,
                },
                ProcessMemory {
                    name: "Memory Compression".into(),
                    key: tm_core::ProcessKey {
                        pid: 4,
                        created_at: Some(1),
                    },
                    commit: Some(5 * gib),
                    private_ws: Some(0),
                    page_io: None,
                    breakdown: None,
                },
            ],
            ..Default::default()
        };
        // Lightly loaded PC where gross PhysicalUsed (28 GiB) > Commit (20 GiB):
        // sys_res saturates to 0, while proc_res = (14-4) - (6+0.5) = 3.5 GiB (ignoring Memory Compression).
        let disk_used = gib / 2;
        assert_eq!(
            est_commit_reserve(&p, Some(28 * gib), disk_used),
            Some(3 * gib + gib / 2)
        );
        // Heavily loaded PC where sys_res exceeds proc_res: sys_res = 20 - (10 + 4 + 0.5) = 5.5 GiB.
        assert_eq!(
            est_commit_reserve(&p, Some(10 * gib), disk_used),
            Some(5 * gib + gib / 2)
        );
        // Missing both commit/active_ram and process data returns None.
        assert_eq!(est_commit_reserve(&Paging::default(), None, 0), None);
    }
}
