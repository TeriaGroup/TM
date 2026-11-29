use super::{Paging, Ui, bytes, egui, rate, status};
use tm_windows::performance::paging::{IoStatus, ProcessMemory};

#[derive(Default)]
pub(super) struct List {
    query: String,
    active_only: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use tm_windows::performance::paging::FileRate;
    #[test]
    fn search_covers_all_processes_and_only_confirmed_events_count_as_activity() {
        let p = Paging {
            processes: (1..=16)
                .map(|pid| ProcessMemory {
                    key: tm_core::ProcessKey {
                        pid,
                        created_at: Some(1),
                    },
                    name: format!("Program{pid}.exe"),
                    commit: Some(500),
                    private_ws: Some(20),
                    page_io: (pid == 15).then_some(FileRate {
                        write: 4096.,
                        ..Default::default()
                    }),
                })
                .collect(),
            ..Default::default()
        };
        let mut list = List::default();
        assert_eq!(list.matching(&p).len(), 16);
        list.query = " PROGRAM1 ".into();
        assert_eq!(list.matching(&p).len(), 8);
        list.active_only = true;
        assert_eq!(list.matching(&p)[0].key.pid, 15);
        list.query = "16".into();
        assert!(list.matching(&p).is_empty());
        list.active_only = false;
        assert_eq!(list.matching(&p)[0].name, "Program16.exe");
    }
}
impl List {
    fn matching<'a>(&self, p: &'a Paging) -> Vec<&'a ProcessMemory> {
        let query = self.query.trim().to_lowercase();
        p.processes
            .iter()
            .filter(|r| {
                (!self.active_only || r.page_io.is_some())
                    && (query.is_empty()
                        || r.name.to_lowercase().contains(&query)
                        || r.key.pid.to_string() == query)
            })
            .collect()
    }
    pub fn show(&mut self, ui: &mut Ui, p: &Paging) {
        ui.heading("Подкачка по процессам");
        if p.service_io {
            ui.weak("Источник обращений: служба мониторинга TM.");
        }
        if let Some((used, size)) = p.totals() {
            ui.label(format!(
                "В файлах занято {} из {}",
                bytes(Some(used)),
                bytes(Some(size))
            ));
        }
        ui.weak("Чтение и запись относятся к потоку, который запросил обмен с файлом подкачки. Windows может записывать страницы разных программ от имени System.");
        if p.io != IoStatus::Live {
            ui.label(status(p));
        } else if let Some(total) = p.rates() {
            let (read, write) = p
                .processes
                .iter()
                .filter_map(|p| p.page_io)
                .fold((total.read, total.write), |(r, w), io| {
                    (r - io.read, w - io.write)
                });
            ui.horizontal_wrapped(|ui| {
                ui.strong(format!("Чтение: {}", rate(Some(total.read))));
                ui.strong(format!("Запись: {}", rate(Some(total.write))));
            });
            if read > 0.5 || write > 0.5 {
                ui.weak(format!(
                    "Без подтверждённого инициатора: чтение {}, запись {}.",
                    rate(Some(read.max(0.))),
                    rate(Some(write.max(0.)))
                ));
            }
        }
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            let label = ui.label("Поиск");
            ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .hint_text("Имя процесса или PID")
                    .desired_width(185.),
            )
            .labelled_by(label.id);
            ui.checkbox(&mut self.active_only, "Только с обращениями");
        });
        let matching = self.matching(p);
        ui.weak(format!(
            "Показано: {} из {}. Сначала активные, затем по выделенной памяти.",
            matching.len(),
            p.processes.len()
        ));
        if matching.is_empty() {
            ui.label(if p.processes.is_empty() {
                "Windows не вернула список процессов."
            } else if !self.query.trim().is_empty() {
                "По этому запросу процессов нет."
            } else {
                "В этом интервале нет обращений с подтверждённым инициатором."
            });
        } else {
            let wide = ui.available_width() >= 580.;
            let line = ui.text_style_height(&egui::TextStyle::Body);
            let width = ui.available_width();
            let mut table = egui_extras::TableBuilder::new(ui)
                .id_salt("paging-process-table")
                .striped(true)
                .max_scroll_height(360.)
                .min_scrolled_height(70.)
                .column(egui_extras::Column::remainder().clip(true));
            if wide {
                for _ in 0..4 {
                    table = table.column(egui_extras::Column::exact((width * 0.15).min(145.)));
                }
            }
            table
                .header(line + 6., |mut h| {
                    h.col(|ui| {
                        ui.strong("Процесс · PID");
                    });
                    if wide {
                        for title in ["Выделено", "Частная ОЗУ", "Чтение", "Запись"]
                        {
                            h.col(|ui| {
                                ui.strong(title);
                            });
                        }
                    }
                })
                .body(|b| {
                    b.rows(
                        if wide { line + 6. } else { line * 3. + 15. },
                        matching.len(),
                        |mut row| {
                            let r = matching[row.index()];
                            let values = [
                                bytes(r.commit),
                                bytes(r.private_ws),
                                rate(r.page_io.map(|v| v.read)),
                                rate(r.page_io.map(|v| v.write)),
                            ];
                            row.col(|ui| {
                                ui.vertical(|ui| {
                                    let title = format!("{} · {}", r.name, r.key.pid);
                                    ui.add(egui::Label::new(&title).truncate())
                                        .on_hover_text(&title);
                                    if !wide {
                                        ui.small(format!(
                                            "Выделено: {} · В ОЗУ: {}",
                                            values[0], values[1]
                                        ));
                                        ui.small(format!(
                                            "Чтение: {} · Запись: {}",
                                            values[2], values[3]
                                        ));
                                    }
                                });
                            });
                            if wide {
                                for v in &values {
                                    row.col(|ui| {
                                        ui.label(v);
                                    });
                                }
                            }
                        },
                    )
                });
        }
        ui.separator();
        ui.weak("«Выделено» — частная выделенная память; «Частная ОЗУ» — её резидентный рабочий набор. Разность не равна объёму на диске. Прочерк означает, что измерения или подтверждённого обращения нет.");
        ui.collapsing("Можно ли увидеть содержимое?", |ui| {
            ui.label("В файле находятся страницы памяти приложений и ядра. У Windows нет открытого счётчика, который перечислял бы объекты внутри страниц или связывал каждый занятый байт с текущим PID.");
        });
    }
}
