use super::{Histories, Theme, chart_for, help::Help};
use eframe::egui::{self, RichText, Ui};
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
    pub fn visible(self, graphs_only: bool) -> Self {
        if graphs_only && matches!(self, Self::Modules | Self::Test | Self::Diagnosis) {
            Self::Overview
        } else {
            self
        }
    }
}
#[derive(Default)]
pub(super) struct View {
    pub tab: Tab,
    system_io: Option<bool>,
    pub disk: Option<u32>,
    process_view: bool,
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
                .map(|n| format!("Диск {n}"))
                .collect::<Vec<_>>()
                .join(", ")
        },
    )
}
fn status(p: &Paging) -> &'static str {
    match &p.files {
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
    }
}
impl View {
    pub fn tabs(&mut self, ui: &mut Ui, p: &Paging) {
        ui.horizontal_wrapped(|ui| {
            for (value, name) in [
                (Tab::Overview, "Обзор"),
                (Tab::Paging, "Файл подкачки"),
                (Tab::Diagnosis, "Диагностика"),
                (Tab::Modules, "Модули"),
                (Tab::Test, "Тесты производительности"),
            ] {
                tm_fluent::tab(ui, &mut self.tab, value, name);
            }
            if self.tab == Tab::Paging
                && let Some((used, total)) = p.totals().filter(|(_, n)| *n > 0)
            {
                ui.label(
                    RichText::new(format!("{} из {}", bytes(Some(used)), bytes(Some(total))))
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
    ) {
        let p = &s.paging;
        let theme = Theme::for_ui(Kind::Memory, ui);
        let chart = |ui: &mut Ui, keys: &[&str], h| {
            let series: Vec<_> = keys
                .iter()
                .filter_map(|k| r.series.iter().find(|m| m.key == *k))
                .collect();
            if !series.is_empty() {
                chart_for(history, r, &series, s.at, span, theme, grid).show(ui, h);
            }
        };
        let totals = p.totals();
        if !summary {
            ui.horizontal_wrapped(|ui| {
                tm_fluent::tab(ui, &mut self.process_view, false, "Сводка по файлам");
                tm_fluent::tab(ui, &mut self.process_view, true, "По процессам");
                if ui.button("Разобрать всплеск").clicked() {
                    self.tab = Tab::Diagnosis;
                }
            });
            if self.process_view {
                self.processes.show(ui, p);
                return;
            }
            ui.horizontal_wrapped(|ui| {
                ui.heading("Подкачка на диске");
                crate::appearance::copy_button(
                    ui,
                    "paging-report",
                    "Копировать сводку",
                    || report(s, r),
                );
            });
            ui.label("Windows может сохранить здесь редко используемые изменённые страницы памяти. Занятое место и текущая активность диска измеряются отдельно.");
            if let Some((used, size)) = totals.filter(|(_, n)| *n > 0) {
                let fraction = percent(used, size).unwrap_or_default();
                let caption = ui.horizontal_wrapped(|ui| {
                    ui.label(crate::appearance::section(
                        ui,
                        &format!("Занято {}", bytes(Some(used))),
                        17.,
                    ));
                    ui.label(format!("из {} · {}", bytes(Some(size)), share(used, size)));
                });
                let (track, bar) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 10.),
                    egui::Sense::hover(),
                );
                bar.widget_info(|| {
                    let mut info = egui::WidgetInfo::labeled(
                        egui::WidgetType::ProgressIndicator,
                        true,
                        "Занято в файлах подкачки",
                    );
                    info.value = Some(fraction * 100.);
                    info
                });
                ui.painter().rect_filled(track, 3., theme.fill);
                if used > 0 {
                    let width = (track.width() * fraction.clamp(0., 1.) as f32)
                        .max(1. / ui.ctx().pixels_per_point())
                        .min(track.width());
                    let fill =
                        egui::Rect::from_min_size(track.min, egui::vec2(width, track.height()));
                    ui.painter()
                        .with_clip_rect(fill)
                        .rect_filled(track, 3., theme.line);
                }
                ui.painter().rect_stroke(
                    track,
                    3.,
                    egui::Stroke::new(1.0_f32, theme.border),
                    egui::StrokeKind::Inside,
                );
                help.attach(
                    ui,
                    caption.response.rect.union(track),
                    "paging-bar",
                    Kind::Memory,
                    "Занято в файлах подкачки",
                    &bytes(Some(used)),
                    s,
                );
                ui.label(
                    RichText::new(format!(
                        "Свободно в файлах: {} · Активных файлов: {}",
                        bytes(size.checked_sub(used)),
                        p.files.as_ref().map_or(0, Vec::len)
                    ))
                    .small()
                    .weak(),
                );
            } else {
                ui.label(status(p));
            }
        }
        if totals.is_some_and(|(_, cap)| cap > 0) {
            chart(ui, &["pf-used"], 68.);
        }
        ui.add_space(6.);
        let mut system_io = self.system_io.unwrap_or(p.rates().is_none());
        ui.horizontal_wrapped(|ui| {
            if ui
                .selectable_value(&mut system_io, false, "Только файл подкачки")
                .clicked()
            {
                self.system_io = Some(false);
            }
            if ui
                .selectable_value(&mut system_io, true, "Весь страничный обмен")
                .clicked()
            {
                self.system_io = Some(true);
            }
        });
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
            chart(ui, &keys, 82.);
            ui.label(
                RichText::new(format!(
                    "Последние {span} с · сплошная — чтение, штриховая — запись"
                ))
                .small()
                .weak(),
            );
        } else {
            ui.label(if system_io {
                "Нет показаний за интервал: нужен второй замер и доступные системные счётчики."
            } else {
                status(p)
            });
        }
        if summary {
            return;
        }
        if system_io {
            ui.label("Общий обмен включает отображённые файлы, EXE и DLL. Это не скорость одного pagefile.sys.");
            if self.system_io.is_none() {
                ui.label(RichText::new(status(p)).small().weak());
            }
        } else if has_history {
            ui.label(status(p));
        }
        ui.horizontal_wrapped(|ui| {
            for key in keys {
                if let Some(m) = r.series.iter().find(|m| m.key == key) {
                    let value = m.unit.format(m.value);
                    let response = ui.label(format!("{}: {value}", m.label));
                    help.attach(ui, response.rect, key, Kind::Memory, &m.label, &value, s);
                }
            }
        });
        ui.add_space(10.);
        ui.label(RichText::new("Активные файлы").strong());
        if let Some(index) = self.disk {
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("Расположение: диск {index}"));
                if ui.button("Все диски").clicked() {
                    self.disk = None;
                }
            });
        }
        if let Some(files) = &p.files {
            let mut shown = 0;
            for f in files.iter().filter(|f| {
                self.disk
                    .is_none_or(|d| f.disks.as_ref().is_some_and(|ds| ds.contains(&d)))
            }) {
                shown += 1;
                egui::CollapsingHeader::new(RichText::new(&f.path).strong())
                    .id_salt(("page-file", &f.path))
                    .default_open(files.len() == 1 || self.disk.is_some())
                    .show(ui, |ui| {
                        rows(ui, help, s, ("file", &f.path), file_rows(f, p.page_size));
                        ui.horizontal_wrapped(|ui| {
                            crate::appearance::copy_button(
                                ui,
                                ("paging-path", &f.path),
                                "Копировать путь",
                                || f.path.clone(),
                            );
                            for disk in f.disks.iter().flatten() {
                                if let Some(target) =
                                    s.resources.iter().find(|r| r.disk_index == Some(*disk))
                                    && ui.button(format!("Открыть диск {disk}")).clicked()
                                {
                                    selected.clone_from(&target.key);
                                }
                            }
                        });
                    });
            }
            if shown == 0 {
                ui.label(
                    if self.disk.is_some()
                        && files
                            .iter()
                            .any(|f| f.disks.as_ref().is_none_or(|ds| ds.is_empty()))
                    {
                        "Windows не подтвердила расположение всех файлов. Откройте «Все диски»."
                    } else if self.disk.is_some() {
                        "На выбранном диске активный файл не найден."
                    } else {
                        "Windows работает без активного файла подкачки."
                    },
                );
            }
        } else {
            ui.label("Данные о файлах недоступны.");
        }
        ui.add_space(8.);
        ui.label(RichText::new("Выделенная память и лимит").strong());
        rows(ui, help, s, "commit", commit_rows(p));
        egui::CollapsingHeader::new("Как понять, что памяти не хватает?").id_salt("paging-pressure").show(ui,|ui|{
            if let Some((_,v))=r.details.iter().find(|(k,v)|k=="Доступно"&&v!="—") {
                ui.label(format!("Сейчас Windows может сразу предоставить {v} оперативной памяти."));
            }
            if let (Some((used,_)),Some(io))=(totals,p.rates()) && used>0 && io.read==0. && io.write==0. {
                ui.label("Файл подкачки занят, но за последний интервал обращений к нему не было.");
            }
            ui.label("Проверяйте вместе доступную ОЗУ, запас до лимита и длительное чтение из файла подкачки. Если доступной памяти мало и чтение совпадает с задержками диска, приложения могут ждать возврата страниц.");
            ui.label("Короткий всплеск ввода страниц при запуске программы обычен: Windows загружает её код. Сам по себе большой файл подкачки не говорит о нехватке ОЗУ.");
        });
        egui::CollapsingHeader::new("Что хранится в файле подкачки?").id_salt("paging-contents").show(ui,|ui|{
            ui.label("Это страницы памяти, а не папка с файлами. Здесь могут быть изменённые частные данные приложений и выгружаемые данные ядра. Чистые страницы EXE, DLL и отображённых файлов обычно можно прочитать из исходного файла.");
            ui.label("Windows сообщает занятый объём, но не публикует перечень содержимого и распределение занятых байтов по процессам. Выгруженная из рабочего набора страница может ещё оставаться в ОЗУ.");
        });
    }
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
                let label = ui.label(RichText::new(key).weak());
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
        lines.push(format!(
            "Все файлы: занято {} из {}, свободно {}",
            bytes(Some(used)),
            bytes(Some(size)),
            bytes(size.checked_sub(used))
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
                    egui::CentralPanel::default().show(ctx, |ui| v.tabs(ui, &p));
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
}
