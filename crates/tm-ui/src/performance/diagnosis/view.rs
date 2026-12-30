use super::*;
use crate::performance::workspace::ExperienceMode;
use eframe::egui::{
    self, Align, Align2, Color32, Layout, Margin, Rect, RichText, Stroke, StrokeKind, Ui, Vec2,
};
use tm_windows::i18n::{fmt_tr, tr};
use tm_windows::performance::Unit;

const MIB: u64 = 1024 * 1024;
const OK_COLOR: Color32 = Color32::from_rgb(76, 178, 122);
const WARN_COLOR: Color32 = Color32::from_rgb(214, 158, 46);
const CRIT_COLOR: Color32 = Color32::from_rgb(220, 92, 84);
const INFO_COLOR: Color32 = Color32::from_rgb(108, 162, 224);
const COMP_COLOR: Color32 = Color32::from_rgb(76, 178, 166);
const PF_COLOR: Color32 = Color32::from_rgb(168, 128, 224);

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
enum GrowthWindow {
    OneMin,
    #[default]
    FiveMin,
    Full,
}

impl GrowthWindow {
    fn duration(self) -> Duration {
        match self {
            Self::OneMin => Duration::from_secs(60),
            Self::FiveMin => Duration::from_secs(300),
            Self::Full => Duration::MAX,
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::OneMin => "1 мин",
            Self::FiveMin => "5 мин",
            Self::Full => "Макс.",
        }
    }
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
enum GrowthFilter {
    #[default]
    All,
    GrowingOnly,
    NewProcs,
}

#[derive(Default)]
pub(in crate::performance) struct View {
    interval: Option<Instant>,
    episode: Option<Instant>,
    metric: String,
    offset: f64,
    guide_open: bool,
    growth_window: GrowthWindow,
    growth_filter: GrowthFilter,
    growth_query: String,
}

fn fmt_bytes(v: Option<u64>) -> String {
    Unit::Bytes.format(v.map(|n| n as f64))
}

fn fmt_signed(n: Option<i128>) -> String {
    n.map_or_else(
        || "—".into(),
        |n| {
            format!(
                "{}{}",
                if n > 0 {
                    "+"
                } else if n < 0 {
                    "−"
                } else {
                    ""
                },
                Unit::Bytes.format(Some(n.abs() as f64))
            )
        },
    )
}

fn fmt_pct(used: u64, total: u64) -> Option<f64> {
    (total > 0).then(|| used as f64 / total as f64)
}

fn fmt_span(d: Duration) -> String {
    let secs = d.as_secs();
    if secs < 90 {
        fmt_tr("{0} с", &[secs.to_string()])
    } else {
        let mins = secs / 60;
        let rem = secs % 60;
        if rem == 0 {
            fmt_tr("{0} мин", &[mins.to_string()])
        } else {
            fmt_tr("{0} мин {1} с", &[mins.to_string(), rem.to_string()])
        }
    }
}

fn paint_bar(
    ui: &Ui,
    track: Rect,
    fraction: f64,
    fill_color: Color32,
    palette: tm_fluent::Palette,
) {
    let track_color = if palette.contrast {
        palette.surface
    } else {
        palette.border.gamma_multiply(0.38)
    };
    ui.painter().rect_filled(track, 3.0, track_color);
    let frac = fraction.clamp(0.0, 1.0) as f32;
    if frac > 0.0 {
        let w = (track.width() * frac)
            .max(2.0 / ui.ctx().pixels_per_point())
            .min(track.width());
        let fill = Rect::from_min_size(track.min, Vec2::new(w, track.height()));
        ui.painter()
            .with_clip_rect(fill)
            .rect_filled(track, 3.0, fill_color);
    }
    if palette.contrast {
        ui.painter().rect_stroke(
            track,
            3.0,
            Stroke::new(1.0_f32, palette.border),
            StrokeKind::Inside,
        );
    }
}

fn journal_stats(book: &Recorder) -> (f64, usize) {
    let mut peak = 0.0_f64;
    let mut bursts = 0usize;
    for v in &book.journal {
        if let Some(r) = v.total {
            let sum = r.read + r.write;
            if sum > peak {
                peak = sum;
            }
            if sum > 0.5 {
                bursts += 1;
            }
        }
    }
    (peak, bursts)
}

pub(super) fn health_verdict(
    book: &Recorder,
    now: Instant,
    top_growth_commit: Option<(&str, i128)>,
) -> (Color32, &'static str, String) {
    if let Some(reason) = book.pressure(now) {
        return (
            CRIT_COLOR,
            "Дефицит памяти · Возможны тормоза",
            fmt_tr(
                "{0} Закройте тяжёлые вкладки или программы из списка «Куда ушла память?» ниже.",
                &[tr(reason).to_owned()],
            ),
        );
    }
    let s = book.summary;
    let ram_frac = s
        .ram_used
        .zip(s.ram_total)
        .and_then(|(u, t)| fmt_pct(u, t))
        .unwrap_or(0.0);
    let commit_frac = s
        .commit_used
        .zip(s.commit_limit)
        .and_then(|(u, t)| fmt_pct(u, t))
        .unwrap_or(0.0);
    let (peak_io, bursts) = journal_stats(book);
    if ram_frac >= 0.85 || commit_frac >= 0.85 {
        return (
            WARN_COLOR,
            "Повышенная нагрузка на память",
            tr("Свободного запаса осталось немного. Понаблюдайте за списком растущих приложений ниже.").to_owned(),
        );
    }
    if peak_io >= 256.0 * 1024.0 {
        return (
            WARN_COLOR,
            "Заметная активность подкачки за последнюю минуту",
            fmt_tr(
                "Пик обмена с pagefile.sys достиг {0} ({1} всплесков). Нажмите «Наибольший обмен» в журнале ниже.",
                &[
                    Unit::BytesPerSecond.format(Some(peak_io)),
                    bursts.to_string(),
                ],
            ),
        );
    }
    if let Some((name, delta)) = top_growth_commit
        && delta >= 512 * i128::from(MIB)
    {
        return (
            WARN_COLOR,
            "Одно приложение быстро набирает память",
            fmt_tr(
                "Лидер роста — {0} ({1}). Проверьте, закрываются ли лишние вкладки или не утекает ли память.",
                &[name.to_owned(), fmt_signed(Some(delta))],
            ),
        );
    }
    let avail = s
        .ram_total
        .zip(s.ram_used)
        .and_then(|(t, u)| t.checked_sub(u));
    let msg = if let Some(a) = avail {
        fmt_tr(
            "Свободной ОЗУ сейчас {0}, обращений к подкачке за последнюю минуту {1}. Система работает спокойно.",
            &[
                fmt_bytes(Some(a)),
                if bursts == 0 {
                    tr("не было").to_owned()
                } else {
                    fmt_tr("почти не было ({0})", &[bursts.to_string()])
                },
            ],
        )
    } else {
        tr("Сборщик анализирует память в фоне. Предупреждение появляется после 10 секунд непрерывного дефицита.")
            .to_owned()
    };
    (OK_COLOR, "Память в норме · Утечек и тормозов не видно", msg)
}

fn draw_guide(ui: &mut Ui, palette: tm_fluent::Palette) {
    let steps = [
        (
            OK_COLOR,
            "1. Контроль нехватки",
            "Если ОЗУ или лимит Commit заполнены ≥ 95 % дольше 10 с, сверху появится предупреждение.",
        ),
        (
            INFO_COLOR,
            "2. Поиск утечек памяти",
            "Сравнивает память программ за 1 мин, 5 мин или весь сбор и выделяет те, кто быстро растёт.",
        ),
        (
            PF_COLOR,
            "3. Чёрный ящик (Ctrl+Alt+F9)",
            "Сохраняет график ЦП, ОЗУ, дисков, GPU и подкачки за 15 с до и 15 с после тормоза.",
        ),
    ];
    egui::Frame::new()
        .fill(if palette.contrast {
            palette.surface
        } else {
            palette.surface.lerp_to_gamma(INFO_COLOR, 0.04)
        })
        .stroke(Stroke::new(1.0_f32, palette.border))
        .corner_radius(6.0)
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.strong(tr("Как пользоваться диагностикой (простыми словами)"));
            ui.add_space(6.0);
            if ui.available_width() >= 680.0 {
                ui.columns(3, |cols| {
                    for (i, (col, title, desc)) in steps.into_iter().enumerate() {
                        let c_ink = if palette.contrast { palette.ink } else { col };
                        cols[i].horizontal(|ui| {
                            ui.colored_label(c_ink, "●");
                            ui.strong(tr(title));
                        });
                        cols[i].label(RichText::new(tr(desc)).small().weak());
                    }
                });
            } else {
                for (col, title, desc) in steps {
                    let c_ink = if palette.contrast { palette.ink } else { col };
                    ui.horizontal_wrapped(|ui| {
                        ui.colored_label(c_ink, "●");
                        ui.strong(tr(title));
                    });
                    ui.label(RichText::new(tr(desc)).small().weak());
                    ui.add_space(3.0);
                }
            }
        });
}

fn report(book: &Recorder, now: Instant, window: GrowthWindow) -> String {
    let comparison = book.apps.compare_window(window.duration());
    let top = comparison
        .as_ref()
        .and_then(|(_, rows)| rows.first())
        .and_then(|d| Some((d.name.as_str(), d.commit?)));
    let (_, v_title, v_desc) = health_verdict(book, now, top);
    let mut lines = vec![
        "Диагностика памяти TM".to_owned(),
        format!("{}: {}", tr(v_title), v_desc),
    ];
    let s = book.summary;
    if let (Some(u), Some(t)) = (s.ram_used, s.ram_total) {
        lines.push(format!(
            "ОЗУ: {} / {} (свободно {})",
            fmt_bytes(Some(u)),
            fmt_bytes(Some(t)),
            fmt_bytes(t.checked_sub(u))
        ));
    }
    if let (Some(u), Some(l)) = (s.commit_used, s.commit_limit) {
        lines.push(format!(
            "Лимит Commit: {} / {} (запас {})",
            fmt_bytes(Some(u)),
            fmt_bytes(Some(l)),
            fmt_bytes(l.checked_sub(u))
        ));
    }
    if let (Some(u), Some(sz)) = (s.pagefile_used, s.pagefile_size) {
        lines.push(format!(
            "pagefile.sys: {} / {}",
            fmt_bytes(Some(u)),
            fmt_bytes(Some(sz))
        ));
    }
    if let (Some(orig), Some(ram)) = (s.compressed_orig, s.compressed_ram) {
        lines.push(format!(
            "Сжато в ОЗУ: {} → {}",
            fmt_bytes(Some(orig)),
            fmt_bytes(Some(ram))
        ));
    }
    let (peak_io, bursts) = journal_stats(book);
    lines.push(format!(
        "Пик подкачки за 60 с: {} ({} всплесков)",
        Unit::BytesPerSecond.format(Some(peak_io)),
        bursts
    ));
    if let Some((span, rows)) = comparison {
        lines.push(format!("Изменение за {}:", fmt_span(span)));
        for r in rows.iter().take(15) {
            lines.push(format!(
                "  {}\tВыделено: {}\tВ ОЗУ: {}\tНовых PID: {}",
                r.name,
                fmt_signed(r.commit),
                fmt_signed(r.resident),
                r.new.map_or_else(|| "—".into(), |n| n.to_string())
            ));
        }
    }
    lines.join("\r\n")
}

impl View {
    pub fn show(&mut self, ui: &mut Ui, source: &Shared, hotkey: bool) {
        self.show_with_mode(ui, source, hotkey, ExperienceMode::Expert);
    }

    pub fn show_with_mode(
        &mut self,
        ui: &mut Ui,
        source: &Shared,
        hotkey: bool,
        mode: ExperienceMode,
    ) {
        // Do not hold the sampler lock while drawing, copying or saving to disk.
        let book = source.lock().unwrap().clone();
        let palette = tm_fluent::Palette::get(ui.ctx());
        let now = Instant::now();
        let comparison = book.apps.compare_window(self.growth_window.duration());
        let top_growth = comparison
            .as_ref()
            .and_then(|(_, rows)| rows.first())
            .and_then(|d| Some((d.name.as_str(), d.commit?)));

        // 1. Header bar
        ui.horizontal_wrapped(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let win = self.growth_window;
                crate::appearance::copy_button(
                    ui,
                    "diagnosis-report",
                    tr("Копировать отчёт"),
                    || report(&book, now, win),
                );
                if ui
                    .selectable_label(self.guide_open, tr("? Как это работает"))
                    .on_hover_text(tr("Показать или скрыть краткую подсказку по диагностике"))
                    .clicked()
                {
                    self.guide_open = !self.guide_open;
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.heading(tr("Диагностика памяти"));
                });
            });
        });
        ui.add_space(6.0);

        // 2. Hero Health Verdict Card
        let (v_color, v_title, v_desc) = health_verdict(&book, now, top_growth);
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

        if self.guide_open {
            ui.add_space(8.0);
            draw_guide(ui, palette);
        }

        ui.add_space(8.0);

        // 3. 4-Card Uniform KPI Strip
        self.show_kpi_strip(ui, &book, comparison.as_ref(), palette);

        ui.add_space(8.0);

        // 4. Growth / Leak Finder ("Куда ушла память?")
        self.show_growth_card(ui, comparison.as_ref(), palette);

        ui.add_space(8.0);

        // 5. Paging Journal (last 60 s)
        self.show_journal_card(ui, &book, palette);

        ui.add_space(8.0);

        // 6. Black-box Episode Recorder (±15 s)
        self.show_episodes_card(ui, &book, source, hotkey, mode, palette);
    }

    fn show_kpi_strip(
        &self,
        ui: &mut Ui,
        book: &Recorder,
        comparison: Option<&(Duration, Vec<growth::Delta>)>,
        palette: tm_fluent::Palette,
    ) {
        let width = ui.available_width();
        let cols = if width >= 860.0 {
            4
        } else if width >= 460.0 {
            2
        } else {
            1
        };
        let s = book.summary;
        let (peak_io, bursts) = journal_stats(book);

        let draw_card = |ui: &mut Ui, idx: usize| {
            egui::Frame::new()
                .fill(palette.surface)
                .stroke(Stroke::new(1.0_f32, palette.border))
                .corner_radius(6.0)
                .inner_margin(Margin::symmetric(11, 9))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    match idx {
                        0 => {
                            ui.label(RichText::new(tr("Свободно ОЗУ")).small().weak());
                            let avail = s
                                .ram_total
                                .zip(s.ram_used)
                                .and_then(|(t, u)| t.checked_sub(u));
                            let used_frac = s
                                .ram_used
                                .zip(s.ram_total)
                                .and_then(|(u, t)| fmt_pct(u, t))
                                .unwrap_or(0.0);
                            let col = if palette.contrast {
                                palette.ink
                            } else if used_frac >= 0.90 {
                                CRIT_COLOR
                            } else if used_frac >= 0.80 {
                                WARN_COLOR
                            } else {
                                INFO_COLOR
                            };
                            ui.allocate_ui_with_layout(
                                Vec2::new(ui.available_width(), 26.0),
                                Layout::left_to_right(Align::BOTTOM),
                                |ui| {
                                    ui.label(RichText::new(fmt_bytes(avail)).size(20.0).strong());
                                    if s.ram_total.is_some() {
                                        ui.weak(format!("/ {}", fmt_bytes(s.ram_total)));
                                    }
                                },
                            );
                            ui.add_space(4.0);
                            let (track, _) = ui.allocate_exact_size(
                                Vec2::new(ui.available_width(), 6.0),
                                egui::Sense::hover(),
                            );
                            paint_bar(ui, track, used_frac, col, palette);
                            ui.add_space(4.0);
                            let comp_note = if let Some(c) = s.compressed_ram.filter(|v| *v > 0) {
                                fmt_tr(" · сжато {0}", &[fmt_bytes(Some(c))])
                            } else {
                                String::new()
                            };
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!(
                                        "{}{}",
                                        fmt_tr(
                                            "Занято {0}",
                                            &[Unit::Percent.format(Some(used_frac * 100.0))],
                                        ),
                                        comp_note
                                    ))
                                    .small()
                                    .weak(),
                                )
                                .truncate(),
                            );
                        }
                        1 => {
                            ui.label(RichText::new(tr("Запас лимита (Commit)")).small().weak());
                            let free = s
                                .commit_limit
                                .zip(s.commit_used)
                                .and_then(|(l, u)| l.checked_sub(u));
                            let frac = s
                                .commit_used
                                .zip(s.commit_limit)
                                .and_then(|(u, l)| fmt_pct(u, l))
                                .unwrap_or(0.0);
                            let col = if palette.contrast {
                                palette.ink
                            } else if frac >= 0.90 {
                                CRIT_COLOR
                            } else if frac >= 0.80 {
                                WARN_COLOR
                            } else {
                                PF_COLOR
                            };
                            ui.allocate_ui_with_layout(
                                Vec2::new(ui.available_width(), 26.0),
                                Layout::left_to_right(Align::BOTTOM),
                                |ui| {
                                    ui.label(RichText::new(fmt_bytes(free)).size(20.0).strong());
                                    if s.commit_limit.is_some() {
                                        ui.weak(format!("/ {}", fmt_bytes(s.commit_limit)));
                                    }
                                },
                            );
                            ui.add_space(4.0);
                            let (track, _) = ui.allocate_exact_size(
                                Vec2::new(ui.available_width(), 6.0),
                                egui::Sense::hover(),
                            );
                            paint_bar(ui, track, frac, col, palette);
                            ui.add_space(4.0);
                            let pf_txt = s
                                .pagefile_used
                                .map_or_else(|| "—".to_owned(), |v| fmt_bytes(Some(v)));
                            ui.add(
                                egui::Label::new(
                                    RichText::new(fmt_tr(
                                        "Выделено {0} · подкачка {1}",
                                        &[Unit::Percent.format(Some(frac * 100.0)), pf_txt],
                                    ))
                                    .small()
                                    .weak(),
                                )
                                .truncate(),
                            );
                        }
                        2 => {
                            ui.label(RichText::new(tr("Пик подкачки (60 с)")).small().weak());
                            let bar_frac = (peak_io / (8.0 * 1024.0 * 1024.0)).clamp(0.0, 1.0);
                            let col = if palette.contrast {
                                palette.ink
                            } else if peak_io >= 256.0 * 1024.0 {
                                WARN_COLOR
                            } else {
                                OK_COLOR
                            };
                            ui.allocate_ui_with_layout(
                                Vec2::new(ui.available_width(), 26.0),
                                Layout::left_to_right(Align::BOTTOM),
                                |ui| {
                                    let head = if bursts == 0 && !book.journal.is_empty() {
                                        tr("Тишина").to_owned()
                                    } else if book.journal.is_empty() {
                                        "—".to_owned()
                                    } else {
                                        Unit::BytesPerSecond.format(Some(peak_io))
                                    };
                                    ui.label(RichText::new(head).size(20.0).strong());
                                },
                            );
                            ui.add_space(4.0);
                            let (track, _) = ui.allocate_exact_size(
                                Vec2::new(ui.available_width(), 6.0),
                                egui::Sense::hover(),
                            );
                            paint_bar(ui, track, bar_frac, col, palette);
                            ui.add_space(4.0);
                            let foot = if bursts == 0 {
                                tr("Диск не тормозит из-за подкачки").to_owned()
                            } else {
                                fmt_tr("Всплесков за минуту: {0}", &[bursts.to_string()])
                            };
                            ui.add(egui::Label::new(RichText::new(foot).small().weak()).truncate());
                        }
                        _ => {
                            ui.label(RichText::new(tr("Главный рост памяти")).small().weak());
                            let top = comparison.and_then(|(_, rows)| {
                                rows.iter().find(|r| r.commit.unwrap_or(0) > 0)
                            });
                            let col = if palette.contrast {
                                palette.ink
                            } else if top
                                .is_some_and(|r| r.commit.unwrap_or(0) >= 256 * i128::from(MIB))
                            {
                                WARN_COLOR
                            } else {
                                COMP_COLOR
                            };
                            ui.allocate_ui_with_layout(
                                Vec2::new(ui.available_width(), 26.0),
                                Layout::left_to_right(Align::BOTTOM),
                                |ui| {
                                    if let Some(t) = top {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(fmt_signed(t.commit))
                                                    .size(20.0)
                                                    .strong(),
                                            )
                                            .truncate(),
                                        );
                                    } else {
                                        ui.label(
                                            RichText::new(if comparison.is_some() {
                                                tr("Стабильно")
                                            } else {
                                                "—"
                                            })
                                            .size(20.0)
                                            .strong(),
                                        );
                                    }
                                },
                            );
                            ui.add_space(4.0);
                            let (track, _) = ui.allocate_exact_size(
                                Vec2::new(ui.available_width(), 6.0),
                                egui::Sense::hover(),
                            );
                            let frac = top.map_or(0.0, |t| {
                                (t.commit.unwrap_or(0) as f64 / (512.0 * MIB as f64))
                                    .clamp(0.0, 1.0)
                            });
                            paint_bar(ui, track, frac, col, palette);
                            ui.add_space(4.0);
                            let foot = match (comparison, top) {
                                (Some((span, _)), Some(t)) => {
                                    format!("{} · {}", t.name, fmt_span(*span))
                                }
                                (Some((span, _)), None) => {
                                    fmt_tr("За {0} роста нет", &[fmt_span(*span)])
                                }
                                _ => tr("Накапливаем данные…").to_owned(),
                            };
                            ui.add(egui::Label::new(RichText::new(foot).small().weak()).truncate());
                        }
                    }
                });
        };

        let mut i = 0usize;
        while i < 4 {
            ui.columns(cols, |c| {
                for cu in c.iter_mut() {
                    if i < 4 {
                        draw_card(cu, i);
                        i += 1;
                    }
                }
            });
            if i < 4 {
                ui.add_space(6.0);
            }
        }
    }

    fn show_growth_card(
        &mut self,
        ui: &mut Ui,
        comparison: Option<&(Duration, Vec<growth::Delta>)>,
        palette: tm_fluent::Palette,
    ) {
        egui::Frame::new()
            .fill(palette.surface)
            .stroke(Stroke::new(1.0_f32, palette.border))
            .corner_radius(6.0)
            .inner_margin(Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.strong(tr("Куда ушла память?"));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        for w in [
                            GrowthWindow::Full,
                            GrowthWindow::FiveMin,
                            GrowthWindow::OneMin,
                        ] {
                            if ui
                                .selectable_label(self.growth_window == w, tr(w.label()))
                                .clicked()
                            {
                                self.growth_window = w;
                            }
                        }
                    });
                });

                let Some((span, all_rows)) = comparison else {
                    ui.add_space(4.0);
                    ui.weak(tr("Нужны два снимка процессов. Для полного сравнения оставьте сбор включённым на пять минут."));
                    return;
                };

                // Plain-language 1-line insight
                let top_pos = all_rows.iter().find(|r| r.commit.unwrap_or(0) >= i128::from(MIB));
                let summary_line = if let Some(t) = top_pos {
                    fmt_tr(
                        "За {0} сильнее всего вырос {1}: {2} выделенной памяти (в ОЗУ {3}).",
                        &[
                            fmt_span(*span),
                            t.name.clone(),
                            fmt_signed(t.commit),
                            fmt_signed(t.resident),
                        ],
                    )
                } else {
                    fmt_tr(
                        "За {0} заметного роста памяти у приложений не обнаружено.",
                        &[fmt_span(*span)],
                    )
                };
                ui.label(RichText::new(summary_line).small().weak());

                ui.add_space(5.0);
                ui.horizontal_wrapped(|ui| {
                    let id = ui.make_persistent_id("diag-growth-search");
                    tm_fluent::search_field(
                        ui,
                        id,
                        &mut self.growth_query,
                        "Поиск приложения",
                        |ui, input| {
                            ui.add(input.hint_text(tr("Поиск приложения")).desired_width(190.0))
                        },
                    );
                    ui.spacing_mut().item_spacing.x = 4.0;
                    for (f, label) in [
                        (GrowthFilter::All, "Все"),
                        (GrowthFilter::GrowingOnly, "Только рост (+)"),
                        (GrowthFilter::NewProcs, "Новые процессы"),
                    ] {
                        if ui
                            .selectable_label(self.growth_filter == f, tr(label))
                            .clicked()
                        {
                            self.growth_filter = f;
                        }
                    }
                });

                let query = self.growth_query.trim().to_lowercase();
                let rows: Vec<_> = all_rows
                    .iter()
                    .filter(|r| {
                        if !query.is_empty() && !r.name.to_lowercase().contains(&query) {
                            return false;
                        }
                        match self.growth_filter {
                            GrowthFilter::All => true,
                            GrowthFilter::GrowingOnly => {
                                r.commit.unwrap_or(0) > 0 || r.resident.unwrap_or(0) > 0
                            }
                            GrowthFilter::NewProcs => r.new.unwrap_or(0) > 0,
                        }
                    })
                    .collect();

                ui.add_space(5.0);
                if rows.is_empty() {
                    ui.weak(if all_rows.is_empty() {
                        tr("Потребление памяти не изменилось.")
                    } else {
                        tr("Нет приложений, подходящих под выбранный фильтр.")
                    });
                    return;
                }

                let max_abs = rows
                    .iter()
                    .filter_map(|r| r.commit.map(i128::unsigned_abs))
                    .max()
                    .unwrap_or(1)
                    .max(1);
                let wide = ui.available_width() >= 640.0;
                let col_rects = |rect: Rect| {
                    let w = rect.width().max(1.0);
                    let x0 = rect.left();
                    let name_w = w * 0.28;
                    let badge_w = w * 0.16;
                    let bar_w = w * 0.18;
                    let commit_w = w * 0.14;
                    let ram_w = w * 0.14;
                    let new_w = (w - name_w - badge_w - bar_w - commit_w - ram_w).max(46.0);
                    let c = |start: f32, width: f32| {
                        Rect::from_min_size(
                            egui::pos2(start, rect.top()),
                            Vec2::new((width - 8.0).max(1.0), rect.height()),
                        )
                    };
                    (
                        c(x0, name_w),
                        c(x0 + name_w, badge_w),
                        c(x0 + name_w + badge_w, bar_w),
                        c(x0 + name_w + badge_w + bar_w, commit_w),
                        c(x0 + name_w + badge_w + bar_w + commit_w, ram_w),
                        Rect::from_min_size(
                            egui::pos2(x0 + name_w + badge_w + bar_w + commit_w + ram_w, rect.top()),
                            Vec2::new(new_w, rect.height()),
                        ),
                    )
                };

                let small_font = egui::TextStyle::Small.resolve(ui.style());
                let body_font = egui::TextStyle::Body.resolve(ui.style());

                if wide {
                    let (hdr, _) = ui.allocate_exact_size(
                        Vec2::new(ui.available_width(), 20.0),
                        egui::Sense::hover(),
                    );
                    let (cn, cb, cbar, cc, cr, cnew) = col_rects(hdr);
                    ui.painter().text(egui::pos2(cn.left(), hdr.center().y), Align2::LEFT_CENTER, tr("Приложение"), small_font.clone(), palette.muted);
                    ui.painter().text(egui::pos2(cb.left(), hdr.center().y), Align2::LEFT_CENTER, tr("Статус"), small_font.clone(), palette.muted);
                    ui.painter().text(egui::pos2(cbar.left(), hdr.center().y), Align2::LEFT_CENTER, tr("Масштаб"), small_font.clone(), palette.muted);
                    ui.painter().text(egui::pos2(cc.right(), hdr.center().y), Align2::RIGHT_CENTER, tr("Выделено"), small_font.clone(), palette.muted);
                    ui.painter().text(egui::pos2(cr.right(), hdr.center().y), Align2::RIGHT_CENTER, tr("В ОЗУ"), small_font.clone(), palette.muted);
                    ui.painter().text(egui::pos2(cnew.right(), hdr.center().y), Align2::RIGHT_CENTER, tr("Новые PID"), small_font.clone(), palette.muted);
                    ui.painter().hline(hdr.x_range(), hdr.bottom(), Stroke::new(1.0_f32, palette.border));
                }

                egui::ScrollArea::vertical()
                    .id_salt("diag-growth-scroll")
                    .max_height(250.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        for (idx, r) in rows.iter().enumerate() {
                            if idx > 0 {
                                ui.painter().hline(
                                    ui.available_rect_before_wrap().x_range(),
                                    ui.cursor().top(),
                                    Stroke::new(1.0_f32, palette.border.gamma_multiply(0.4)),
                                );
                            }
                            let c_delta = r.commit.unwrap_or(0);
                            let r_delta = r.resident.unwrap_or(0);
                            let (badge_text, badge_color) = if c_delta >= 64 * i128::from(MIB) {
                                ("↑ Растёт", WARN_COLOR)
                            } else if c_delta <= -32 * i128::from(MIB) {
                                ("↓ Освободил", OK_COLOR)
                            } else if r.new.unwrap_or(0) > 0 {
                                ("+ Процессы", INFO_COLOR)
                            } else {
                                ("Незначительно", palette.muted)
                            };
                            let b_col = if palette.contrast {
                                palette.ink
                            } else {
                                badge_color
                            };
                            let row_h = if wide { 29.0 } else { 46.0 };
                            let (rect, resp) = ui.allocate_exact_size(
                                Vec2::new(ui.available_width(), row_h),
                                egui::Sense::hover(),
                            );
                            if resp.hovered() {
                                ui.painter().rect_filled(
                                    rect,
                                    4.0,
                                    ui.visuals().widgets.hovered.weak_bg_fill,
                                );
                            }
                            let commit_txt = fmt_signed(r.commit);
                            let ram_txt = fmt_signed(r.resident);
                            let new_txt = r.new.map_or_else(|| "—".into(), |n| {
                                if n > 0 { format!("+{n}") } else { "0".into() }
                            });
                            let commit_col = if palette.contrast {
                                palette.ink
                            } else if c_delta >= 64 * i128::from(MIB) {
                                WARN_COLOR
                            } else if c_delta < 0 {
                                OK_COLOR
                            } else {
                                palette.ink
                            };
                            let ram_col = if palette.contrast {
                                palette.ink
                            } else if r_delta >= 64 * i128::from(MIB) {
                                INFO_COLOR
                            } else if r_delta < 0 {
                                OK_COLOR
                            } else {
                                palette.ink
                            };

                            if wide {
                                let (cn, cb, cbar, cc, cr, cnew) = col_rects(rect);
                                draw_clipped(ui, &r.name, body_font.clone(), palette.ink, cn, Align2::LEFT_CENTER);
                                let bg = ui.fonts(|f| f.layout_no_wrap(tr(badge_text).to_owned(), small_font.clone(), b_col));
                                let bw = (bg.size().x + 12.0).min(cb.width());
                                let pill = Rect::from_min_size(
                                    egui::pos2(cb.left(), cb.center().y - 9.5),
                                    Vec2::new(bw, 19.0),
                                );
                                let pill_fill = if palette.contrast {
                                    palette.surface
                                } else if badge_color == palette.muted {
                                    palette.control
                                } else {
                                    badge_color.gamma_multiply(0.14)
                                };
                                ui.painter().rect_filled(pill, 9.5, pill_fill);
                                draw_clipped(ui, tr(badge_text), small_font.clone(), b_col, pill.shrink2(Vec2::new(4.0, 0.0)), Align2::CENTER_CENTER);

                                let track = Rect::from_center_size(cbar.center(), Vec2::new(cbar.width(), 7.0));
                                let bar_frac = (c_delta.unsigned_abs() as f64 / max_abs as f64).clamp(0.0, 1.0);
                                let bar_col = if palette.contrast {
                                    palette.ink
                                } else if c_delta > 0 {
                                    WARN_COLOR
                                } else if c_delta < 0 {
                                    OK_COLOR
                                } else {
                                    palette.muted
                                };
                                paint_bar(ui, track, bar_frac, bar_col, palette);

                                draw_clipped(ui, &commit_txt, small_font.clone(), commit_col, cc, Align2::RIGHT_CENTER);
                                draw_clipped(ui, &ram_txt, small_font.clone(), ram_col, cr, Align2::RIGHT_CENTER);
                                draw_clipped(ui, &new_txt, small_font.clone(), palette.muted, cnew, Align2::RIGHT_CENTER);
                            } else {
                                ui.painter().text(
                                    egui::pos2(rect.left(), rect.top() + 12.0),
                                    Align2::LEFT_CENTER,
                                    &r.name,
                                    body_font.clone(),
                                    palette.ink,
                                );
                                ui.painter().text(
                                    egui::pos2(rect.right(), rect.top() + 12.0),
                                    Align2::RIGHT_CENTER,
                                    tr(badge_text),
                                    small_font.clone(),
                                    b_col,
                                );
                                ui.painter().text(
                                    egui::pos2(rect.left(), rect.top() + 32.0),
                                    Align2::LEFT_CENTER,
                                    fmt_tr(
                                        "Выделено: {0} · В ОЗУ: {1} · Новых: {2}",
                                        &[commit_txt.clone(), ram_txt.clone(), new_txt.clone()],
                                    ),
                                    small_font.clone(),
                                    palette.muted,
                                );
                            }
                            resp.on_hover_ui(|ui| {
                                ui.strong(&r.name);
                                ui.separator();
                                ui.label(fmt_tr("Изменение выделенной памяти: {0}", &[commit_txt.clone()]));
                                ui.label(fmt_tr("Изменение в ОЗУ: {0}", &[ram_txt.clone()]));
                                ui.label(fmt_tr("Текущая выделенная память: {0}", &[fmt_bytes(r.current_commit)]));
                                ui.label(fmt_tr("Текущая память в ОЗУ: {0}", &[fmt_bytes(r.current_resident)]));
                                ui.label(fmt_tr("Новых процессов (PID): {0}", &[new_txt.clone()]));
                            });
                        }
                    });
            });
    }

    fn show_journal_card(&mut self, ui: &mut Ui, book: &Recorder, palette: tm_fluent::Palette) {
        let (peak_io, bursts) = journal_stats(book);
        egui::Frame::new()
            .fill(palette.surface)
            .stroke(Stroke::new(1.0_f32, palette.border))
            .corner_radius(6.0)
            .inner_margin(Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.strong(tr("Журнал подкачки (последние 60 с)"));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let (pill_text, pill_col) = if bursts == 0 && !book.journal.is_empty() {
                            (tr("Тишина · 0 Б/с").to_owned(), OK_COLOR)
                        } else if book.journal.is_empty() {
                            (tr("Ожидание").to_owned(), palette.muted)
                        } else {
                            (
                                fmt_tr("Пик: {0}", &[Unit::BytesPerSecond.format(Some(peak_io))]),
                                WARN_COLOR,
                            )
                        };
                        let col = if palette.contrast { palette.ink } else { pill_col };
                        ui.label(RichText::new(pill_text).small().color(col));
                    });
                });

                let Some(last) = book.journal.back() else {
                    ui.add_space(4.0);
                    ui.weak(tr("Ожидание первого замера."));
                    return;
                };
                let end = book.last.unwrap_or(last.at);
                let index = self
                    .interval
                    .and_then(|t| book.journal.iter().position(|p| p.at == t))
                    .unwrap_or(book.journal.len() - 1);
                let age = |t: Instant| -(end - t).as_secs_f64();
                let rows: Vec<_> = book
                    .journal
                    .iter()
                    .map(|v| {
                        (
                            age(v.at),
                            [v.total.map(|r| r.read), v.total.map(|r| r.write)],
                        )
                    })
                    .collect();
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(if palette.contrast { palette.ink } else { INFO_COLOR }, "●");
                    ui.label(RichText::new(tr("Чтение")).small());
                    ui.colored_label(if palette.contrast { palette.ink } else { WARN_COLOR }, "●");
                    ui.label(RichText::new(tr("Запись")).small());
                    ui.weak(tr("· Нажмите на график или выберите пик кнопкой ниже"));
                });
                ui.add_space(3.0);
                let mut chosen = super::super::sample_plot::show(
                    ui,
                    &rows,
                    [-60., 0.],
                    10.,
                    Some(rows[index].0),
                    |v| Unit::BytesPerSecond.format(Some(v)),
                );
                ui.add_space(5.0);
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(index > 0, egui::Button::new(tr("Предыдущий")))
                        .clicked()
                    {
                        chosen = Some(index - 1);
                    }
                    if ui
                        .add_enabled(index + 1 < rows.len(), egui::Button::new(tr("Следующий")))
                        .clicked()
                    {
                        chosen = Some(index + 1);
                    }
                    if ui.button(tr("Наибольший обмен")).clicked()
                        && let Some((i, _)) = book
                            .journal
                            .iter()
                            .enumerate()
                            .filter_map(|(i, v)| Some((i, v.total?.read + v.total?.write)))
                            .max_by(|a, b| a.1.total_cmp(&b.1))
                    {
                        chosen = Some(i);
                    }
                    if ui.button(tr("Последний")).clicked() {
                        self.interval = None;
                        chosen = None;
                    }
                });
                if let Some(i) = chosen {
                    self.interval = Some(book.journal[i].at);
                }
                let v = self
                    .interval
                    .and_then(|at| book.journal.iter().find(|p| p.at == at))
                    .unwrap_or(last);

                ui.add_space(5.0);
                egui::Frame::new()
                    .fill(if palette.contrast {
                        palette.surface
                    } else {
                        palette.control.gamma_multiply(0.45)
                    })
                    .stroke(Stroke::new(1.0_f32, palette.border.gamma_multiply(0.7)))
                    .corner_radius(5.0)
                    .inner_margin(Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            RichText::new(fmt_tr(
                                "За {0} с до последнего снимка · {1}",
                                &[
                                    format!("{:.1}", -age(v.at)),
                                    v.duration.map_or_else(
                                        || tr("длительность замера неизвестна").to_string(),
                                        |d| {
                                            fmt_tr(
                                                "интервал {0} с",
                                                &[format!("{:.2}", d.as_secs_f64()).replace(
                                                    '.',
                                                    if tm_windows::i18n::current()
                                                        == tm_windows::i18n::Lang::Ru
                                                    {
                                                        ","
                                                    } else {
                                                        "."
                                                    },
                                                )],
                                            )
                                        },
                                    ),
                                ],
                            ))
                            .small()
                            .weak(),
                        );
                        let Some(total) = v.total else {
                            ui.weak(match v.status {
                                IoStatus::Partial => tr("Измерена только часть файлов; общий обмен неизвестен."),
                                IoStatus::Incomplete => tr("Часть событий потеряна."),
                                IoStatus::Waiting => tr("Ожидание интервала трассировки."),
                                _ => tr("Нет данных о трафике файлов подкачки."),
                            });
                            return;
                        };
                        let traffic = |r: FileRate| {
                            let cell = |vps: f64| {
                                let rate = Unit::BytesPerSecond.format(Some(vps));
                                v.duration.map_or(rate.clone(), |dt| {
                                    format!(
                                        "{} ({rate})",
                                        Unit::Bytes.format(Some(vps * dt.as_secs_f64()))
                                    )
                                })
                            };
                            fmt_tr("чтение {0}, запись {1}", &[cell(r.read), cell(r.write)])
                        };
                        ui.strong(fmt_tr("Всего: {0}", &[traffic(total)]));
                        if total.read + total.write <= 0.5 {
                            ui.label(
                                RichText::new(tr(
                                    "В этот момент обращений к pagefile.sys не было — память работала напрямую из ОЗУ.",
                                ))
                                .small()
                                .weak(),
                            );
                        } else {
                            let max_issuer = v
                                .issuers
                                .iter()
                                .map(|(_, r)| r.read + r.write)
                                .fold(0.0_f64, f64::max)
                                .max(1.0);
                            for (who, r) in &v.issuers {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(format!("{who}: {}", traffic(*r)));
                                });
                                let (track, _) = ui.allocate_exact_size(
                                    Vec2::new((ui.available_width() * 0.45).min(240.0), 4.0),
                                    egui::Sense::hover(),
                                );
                                paint_bar(
                                    ui,
                                    track,
                                    ((r.read + r.write) / max_issuer).clamp(0.0, 1.0),
                                    if palette.contrast {
                                        palette.ink
                                    } else {
                                        WARN_COLOR
                                    },
                                    palette,
                                );
                            }
                            ui.add_space(2.0);
                            ui.weak(tr(
                                "Указан инициатор операции. System может записывать страницы других процессов.",
                            ));
                        }
                    });
            });
    }

    fn show_episodes_card(
        &mut self,
        ui: &mut Ui,
        book: &Recorder,
        source: &Shared,
        hotkey: bool,
        mode: ExperienceMode,
        palette: tm_fluent::Palette,
    ) {
        let now = Instant::now();
        let active_rem = book.episodes.front().and_then(|e| {
            let elapsed = now.saturating_duration_since(e.mark);
            (elapsed <= WING).then_some((WING - elapsed).as_secs() + 1)
        });

        egui::Frame::new()
            .fill(palette.surface)
            .stroke(Stroke::new(1.0_f32, palette.border))
            .corner_radius(6.0)
            .inner_margin(Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.strong(tr("Эпизод «Компьютер тормозит» (Чёрный ящик ±15 с)"));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let (txt, col) = if hotkey {
                            (tr("Ctrl+Alt+F9 активна"), OK_COLOR)
                        } else {
                            (tr("Запись по кнопке"), palette.muted)
                        };
                        ui.label(
                            RichText::new(txt)
                                .small()
                                .color(if palette.contrast { palette.ink } else { col }),
                        );
                    });
                });
                ui.label(
                    RichText::new(if hotkey {
                        tr("Нажмите Ctrl+Alt+F9 в любой момент (даже в игре или браузере) — TM сохранит ЦП, ОЗУ, диски, GPU и подкачку за 15 с до и 15 с после нажатия.")
                    } else {
                        tr("Записываются ЦП, ОЗУ, диски, GPU и подкачка за 15 секунд до и 15 секунд после нажатия кнопки. Системное сочетание Ctrl+Alt+F9 сейчас недоступно.")
                    })
                    .small()
                    .weak(),
                );
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    let btn_text = if let Some(rem) = active_rem {
                        fmt_tr("Запись эпизода… ({0} с)", &[rem.to_string()])
                    } else {
                        tr("Записать эпизод").to_owned()
                    };
                    if ui
                        .add_enabled(active_rem.is_none(), egui::Button::new(btn_text))
                        .clicked()
                    {
                        source.lock().unwrap().mark(now);
                        ui.ctx().request_repaint();
                        self.episode = None;
                    }
                    if let Some(dir) = &book.directory
                        && ui.button(tr("Открыть папку записей")).clicked()
                    {
                        let _ = std::process::Command::new("explorer.exe").arg(dir).spawn();
                    }
                });
                ui.label(
                    RichText::new(tr("Сохраняется автоматически в %LOCALAPPDATA%\\TM-TaskManager\\Episodes (в окне показаны последние 8 записей)."))
                        .small()
                        .weak(),
                );

                let Some(latest) = book.episodes.front() else {
                    return;
                };
                ui.add_space(6.0);
                ui.separator();
                ui.add_space(4.0);
                let mut current = self
                    .episode
                    .and_then(|t| book.episodes.iter().position(|e| e.mark == t))
                    .unwrap_or(0);
                ui.horizontal_wrapped(|ui| {
                    egui::ComboBox::from_label(tr("Эпизод"))
                        .selected_text(&book.episodes[current].stamp)
                        .show_ui(ui, |ui| {
                            for (i, e) in book.episodes.iter().enumerate() {
                                ui.selectable_value(&mut current, i, &e.stamp);
                            }
                        });
                    if ui.button(tr("Копировать TSV")).clicked() {
                        ui.ctx().copy_text(book.episodes[current].report());
                    }
                });
                let e = &book.episodes[current];
                self.episode = (e.mark != latest.mark).then_some(e.mark);
                if let Some(result) = &e.saved {
                    match result {
                        Ok(path) => {
                            ui.label(
                                RichText::new(fmt_tr("Сохранено: {0}", &[path.display().to_string()]))
                                    .small()
                                    .color(if palette.contrast { palette.ink } else { OK_COLOR }),
                            );
                        }
                        Err(err) => {
                            ui.label(fmt_tr("Эпизод не сохранён: {0}", &[err.to_string()]));
                            if !e.points.is_empty() && ui.button(tr("Повторить сохранение")).clicked() {
                                super::save_episode(source, e.mark);
                            }
                        }
                    }
                }
                if e.points.is_empty() {
                    ui.weak(tr("В интервале записи пока нет данных. Проверьте, не приостановлено ли обновление."));
                    return;
                }

                // Auto-generated 4-chip Episode Summary
                let es = e.summary();
                ui.add_space(5.0);
                let chips = [
                    ("Пик ЦП", Unit::Percent.format(es.peak_cpu), INFO_COLOR),
                    ("Мин. свободно ОЗУ", Unit::Bytes.format(es.min_avail_ram), COMP_COLOR),
                    ("Макс. отклик диска", Unit::Milliseconds.format(es.peak_disk_ms), WARN_COLOR),
                    ("Пик подкачки", Unit::BytesPerSecond.format(es.peak_page_io), PF_COLOR),
                ];
                let chip_cols = if ui.available_width() >= 640.0 { 4 } else { 2 };
                let mut ci = 0usize;
                while ci < 4 {
                    ui.columns(chip_cols, |c| {
                        for cu in c.iter_mut() {
                            if ci < 4 {
                                let (label, val, col) = &chips[ci];
                                egui::Frame::new()
                                    .fill(if palette.contrast {
                                        palette.surface
                                    } else {
                                        palette.control.gamma_multiply(0.45)
                                    })
                                    .stroke(Stroke::new(1.0_f32, palette.border.gamma_multiply(0.7)))
                                    .corner_radius(5.0)
                                    .inner_margin(Margin::symmetric(9, 6))
                                    .show(cu, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.horizontal(|ui| {
                                            ui.colored_label(if palette.contrast { palette.ink } else { *col }, "●");
                                            ui.label(RichText::new(tr(label)).small().weak());
                                        });
                                        ui.strong(val);
                                    });
                                ci += 1;
                            }
                        }
                    });
                    if ci < 4 {
                        ui.add_space(4.0);
                    }
                }

                ui.add_space(6.0);
                let keys: std::collections::BTreeSet<_> = e
                    .points
                    .iter()
                    .flat_map(|p| p.values.iter().map(|(k, _, _)| k.as_str()))
                    .collect();
                if !keys.contains(self.metric.as_str()) {
                    self.metric = keys.first().unwrap().to_string();
                }
                egui::ComboBox::from_label(tr("Показатель"))
                    .selected_text(&self.metric)
                    .show_ui(ui, |ui| {
                        for key in keys {
                            ui.selectable_value(&mut self.metric, key.to_owned(), key);
                        }
                    });
                let mut unit = Unit::Percent;
                let rows: Vec<_> = e
                    .points
                    .iter()
                    .map(|p| {
                        let metric = p.values.iter().find(|(k, _, _)| k == &self.metric);
                        if let Some((_, u, _)) = metric {
                            unit = *u;
                        }
                        (e.seconds(p.at), [metric.and_then(|m| m.2)])
                    })
                    .collect();
                let nearest = rows
                    .iter()
                    .enumerate()
                    .min_by(|(_, a), (_, b)| {
                        (a.0 - self.offset)
                            .abs()
                            .total_cmp(&(b.0 - self.offset).abs())
                    })
                    .unwrap()
                    .0;
                let index = super::super::sample_plot::show(
                    ui,
                    &rows,
                    [-15., 15.],
                    10.,
                    Some(rows[nearest].0),
                    |v| unit.format(Some(v)),
                )
                .unwrap_or(nearest);
                ui.weak(tr("−15 с до отметки / +15 с после. Выберите точку для просмотра остальных показателей."));
                let mut selected = index;
                egui::ComboBox::from_label(tr("Время от нажатия"))
                    .selected_text(format!("{:+.2} с", rows[index].0))
                    .show_ui(ui, |ui| {
                        for (i, (t, _)) in rows.iter().enumerate() {
                            ui.selectable_value(&mut selected, i, format!("{t:+.2} с"));
                        }
                    });
                if selected != nearest {
                    self.offset = rows[selected].0;
                }
                ui.collapsing(tr("Все показатели в выбранный момент"), |ui| {
                    for (k, u, v) in &e.points[selected].values {
                        ui.label(format!("{k}: {}", u.format(*v)));
                    }
                });
                if mode == ExperienceMode::Expert {
                    ui.collapsing(tr("Значения по времени"), |ui| {
                        for (t, [v]) in &rows {
                            ui.label(format!("{t:+.2} с   {}", unit.format(*v)));
                        }
                    });
                }
            });
    }
}

fn draw_clipped(
    ui: &Ui,
    text: &str,
    font: egui::FontId,
    color: Color32,
    rect: Rect,
    align: Align2,
) {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width().max(1.0));
    let galley = ui.fonts(|f| f.layout_job(job));
    let pos = match align {
        Align2::LEFT_CENTER => egui::pos2(rect.left(), rect.center().y - galley.size().y * 0.5),
        Align2::RIGHT_CENTER => egui::pos2(
            rect.right() - galley.size().x,
            rect.center().y - galley.size().y * 0.5,
        ),
        _ => egui::pos2(
            rect.center().x - galley.size().x * 0.5,
            rect.center().y - galley.size().y * 0.5,
        ),
    };
    ui.painter().galley(pos, galley, color);
}
