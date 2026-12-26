use super::*;
use eframe::egui::{self, Ui};
use tm_windows::i18n::{fmt_tr, tr};
use tm_windows::performance::Unit;

#[derive(Default)]
pub(in crate::performance) struct View {
    interval: Option<Instant>,
    episode: Option<Instant>,
    metric: String,
    offset: f64,
}
impl View {
    pub fn show(&mut self, ui: &mut Ui, source: &Shared, hotkey: bool) {
        // Do not hold the sampler lock while drawing, copying or saving to disk.
        let book = source.lock().unwrap().clone();
        ui.heading(tr("Диагностика памяти"));
        if let Some(reason) = book.pressure(Instant::now()) {
            ui.strong(reason);
        }
        ui.weak(tr("Живые данные сборщика. Предупреждение появляется после 10 секунд непрерывного дефицита."));
        self.journal(ui, &book);
        ui.separator();
        ui.heading(tr("Куда ушла память?"));
        if let Some((span, rows)) = book.apps.compare() {
            ui.label(fmt_tr("Изменение за {0} с · группировка по имени файла, порядок по приросту выделенной памяти.", &[span.as_secs().to_string()]));
            if rows.is_empty() {
                ui.weak(tr("Потребление памяти не изменилось."));
            }
            let signed = |n: Option<i128>| {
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
            };
            let wide = ui.available_width() >= 500.;
            let line = ui.text_style_height(&egui::TextStyle::Body) + 4.;
            use egui_extras::{Column, TableBuilder};
            let mut table = TableBuilder::new(ui)
                .id_salt("app-growth")
                .striped(true)
                .max_scroll_height(185.)
                .min_scrolled_height(line)
                .column(Column::remainder().clip(true));
            if wide {
                for _ in 0..3 {
                    table = table.column(Column::auto());
                }
            }
            table
                .header(line, |mut h| {
                    h.col(|ui| {
                        ui.strong(tr("Приложение"));
                    });
                    if wide {
                        for text in ["Выделено", "В ОЗУ", "Новых процессов"]
                        {
                            h.col(|ui| {
                                ui.strong(text);
                            });
                        }
                    }
                })
                .body(|b| {
                    b.rows(
                        if wide { line } else { line * 3. },
                        rows.len(),
                        |mut row| {
                            let r = &rows[row.index()];
                            let values = [
                                signed(r.commit),
                                signed(r.resident),
                                r.new.map_or_else(|| "—".into(), |n| n.to_string()),
                            ];
                            row.col(|ui| {
                                ui.vertical(|ui| {
                                    ui.add(egui::Label::new(&r.name).truncate())
                                        .on_hover_text(&r.name);
                                    if !wide {
                                        ui.small(fmt_tr(
                                            "Выделено: {0} · В ОЗУ: {1}",
                                            &[values[0].clone(), values[1].clone()],
                                        ));
                                        ui.small(fmt_tr(
                                            "Новых процессов: {0}",
                                            &[values[2].clone()],
                                        ));
                                    }
                                });
                            });
                            if wide {
                                for v in values {
                                    row.col(|ui| {
                                        ui.label(v);
                                    });
                                }
                            }
                        },
                    )
                });
        } else {
            ui.weak(tr("Нужны два снимка процессов. Для полного сравнения оставьте сбор включённым на пять минут."));
        }
        ui.separator();
        self.episodes(ui, &book, source, hotkey);
    }
    fn journal(&mut self, ui: &mut Ui, book: &Recorder) {
        ui.heading(tr("Журнал подкачки"));
        let Some(last) = book.journal.back() else {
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
            ui.colored_label(ui.visuals().hyperlink_color, "Чтение");
            ui.colored_label(ui.visuals().warn_fg_color, "Запись");
            ui.weak(tr("Последние 60 с · выберите пик на графике"));
        });
        let mut chosen =
            super::super::sample_plot::show(ui, &rows, [-60., 0.], 10., Some(rows[index].0), |v| {
                Unit::BytesPerSecond.format(Some(v))
            });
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
        ui.label(fmt_tr(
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
                                if tm_windows::i18n::current() == tm_windows::i18n::Lang::Ru {
                                    ","
                                } else {
                                    "."
                                },
                            )],
                        )
                    },
                ),
            ],
        ));
        let Some(total) = v.total else {
            ui.weak(match v.status {
                IoStatus::Partial => "Измерена только часть файлов; общий обмен неизвестен.",
                IoStatus::Incomplete => "Часть событий потеряна.",
                IoStatus::Waiting => "Ожидание интервала трассировки.",
                _ => "Нет данных о трафике файлов подкачки.",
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
        for (who, r) in &v.issuers {
            ui.label(format!("{who}: {}", traffic(*r)));
        }
        ui.weak(tr(
            "Указан инициатор операции. System может записывать страницы других процессов.",
        ));
    }
    fn episodes(&mut self, ui: &mut Ui, book: &Recorder, source: &Shared, hotkey: bool) {
        ui.heading(tr("Эпизод «Компьютер тормозит»"));
        ui.label(if hotkey {"Ctrl+Alt+F9 работает и вне окна TM. Записываются 15 секунд до и после нажатия."}else{"Записываются 15 секунд до и после нажатия. Системное сочетание Ctrl+Alt+F9 недоступно; используйте кнопку."});
        let now = Instant::now();
        let active = book
            .episodes
            .front()
            .is_some_and(|e| now.saturating_duration_since(e.mark) <= WING);
        if ui
            .add_enabled(
                !active,
                egui::Button::new(if active {
                    "Запись эпизода…"
                } else {
                    "Записать эпизод"
                }),
            )
            .clicked()
        {
            source.lock().unwrap().mark(now);
            ui.ctx().request_repaint();
            self.episode = None;
        }
        ui.weak(tr("Эпизод сохраняется автоматически в %LOCALAPPDATA%\\TM-TaskManager\\Episodes. В окне остаются последние восемь записей."));
        let Some(latest) = book.episodes.front() else {
            return;
        };
        let mut current = self
            .episode
            .and_then(|t| book.episodes.iter().position(|e| e.mark == t))
            .unwrap_or(0);
        egui::ComboBox::from_label("Эпизод")
            .selected_text(&book.episodes[current].stamp)
            .show_ui(ui, |ui| {
                for (i, e) in book.episodes.iter().enumerate() {
                    ui.selectable_value(&mut current, i, &e.stamp);
                }
            });
        let e = &book.episodes[current];
        self.episode = (e.mark != latest.mark).then_some(e.mark);
        if let Some(result) = &e.saved {
            match result {
                Ok(path) => {
                    ui.label(fmt_tr("Сохранено: {0}", &[path.display().to_string()]));
                }
                Err(err) => {
                    ui.label(fmt_tr("Эпизод не сохранён: {0}", &[err.to_string()]));
                    if !e.points.is_empty() && ui.button(tr("Повторить сохранение")).clicked()
                    {
                        super::save_episode(source, e.mark);
                    }
                }
            }
        }
        if e.points.is_empty() {
            ui.weak(
                "В интервале записи пока нет данных. Проверьте, не приостановлено ли обновление.",
            );
            return;
        }
        let keys: std::collections::BTreeSet<_> = e
            .points
            .iter()
            .flat_map(|p| p.values.iter().map(|(k, _, _)| k.as_str()))
            .collect();
        if !keys.contains(self.metric.as_str()) {
            self.metric = keys.first().unwrap().to_string();
        }
        egui::ComboBox::from_label("Показатель")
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
        ui.weak(
            "−15 с до отметки / +15 с после. Выберите точку для просмотра остальных показателей.",
        );
        let mut selected = index;
        egui::ComboBox::from_label("Время от нажатия")
            .selected_text(format!("{:+.2} с", rows[index].0))
            .show_ui(ui, |ui| {
                for (i, (t, _)) in rows.iter().enumerate() {
                    ui.selectable_value(&mut selected, i, format!("{t:+.2} с"));
                }
            });
        if selected != nearest {
            self.offset = rows[selected].0;
        }
        ui.collapsing(
            "Все показатели в выбранный момент",
            |ui| {
                for (k, u, v) in &e.points[selected].values {
                    ui.label(format!("{k}: {}", u.format(*v)));
                }
            },
        );
        ui.collapsing("Значения по времени", |ui| {
            for (t, [v]) in &rows {
                ui.label(format!("{t:+.2} с   {}", unit.format(*v)));
            }
        });
        ui.horizontal_wrapped(|ui| {
            if ui.button(tr("Копировать TSV")).clicked() {
                ui.ctx().copy_text(e.report());
            }
        });
    }
}
