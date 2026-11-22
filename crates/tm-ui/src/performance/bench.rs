use eframe::egui::{self, Ui};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
    },
    time::{Duration, Instant},
};
use tm_windows::performance::benchmark::{self, Failure, Mode, ResultRow, Update};

enum Message {
    Step(Update),
    End(Result<(), Failure>, Duration),
}
struct Run {
    stop: Arc<AtomicBool>,
    rx: Receiver<Message>,
    at: Instant,
}
impl Drop for Run {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}
pub(super) struct Bench {
    run: Option<Run>,
    mode: Mode,
    mib: usize,
    rows: Vec<ResultRow>,
    phase: String,
    progress: f32,
    outcome: Option<(String, bool)>,
    configuration: String,
}
impl Default for Bench {
    fn default() -> Self {
        Self {
            run: None,
            mode: Mode::Quick,
            mib: 256,
            rows: vec![],
            phase: String::new(),
            progress: 0.,
            outcome: None,
            configuration: String::new(),
        }
    }
}
impl Bench {
    pub fn has_report(&self) -> bool {
        self.run.is_some() || self.outcome.is_some() || !self.rows.is_empty()
    }
    fn start(&mut self, ctx: egui::Context) {
        if self.run.is_some() {
            return;
        }
        let (mode, mib) = (self.mode, self.mib);
        let (stop, (tx, rx)) = (Arc::new(AtomicBool::new(false)), mpsc::channel());
        let token = stop.clone();
        let at = Instant::now();
        self.rows.clear();
        self.progress = 0.;
        self.phase = "Подготовка".into();
        self.outcome = None;
        self.configuration = format!(
            "{} · {mib} МиБ · один поток",
            if mode == Mode::Quick {
                "Быстрый тест"
            } else {
                "Расширенный тест"
            }
        );
        match std::thread::Builder::new()
            .name("memory-cache-test".into())
            .spawn(move || {
                let result = benchmark::run(mode, mib, &token, |e| {
                    let _ = tx.send(Message::Step(e));
                    ctx.request_repaint();
                });
                let _ = tx.send(Message::End(result, at.elapsed()));
                ctx.request_repaint();
            }) {
            Ok(_) => self.run = Some(Run { stop, rx, at }),
            Err(e) => self.outcome = Some((e.to_string(), true)),
        }
    }
    fn poll(&mut self) {
        let Some(run) = &self.run else { return };
        loop {
            match run.rx.try_recv() {
                Ok(Message::Step(Update::Measurement(row))) => self.rows.push(row),
                Ok(Message::Step(Update::Progress {
                    phase,
                    completed,
                    total,
                })) => {
                    self.phase = phase;
                    self.progress = completed as f32 / total.max(1) as f32;
                }
                Ok(Message::End(result, t)) => {
                    self.outcome = Some(match result {
                        Ok(()) => (
                            format!(
                                "Проверено {} МиБ за {} с. Ошибок в проверенном буфере не найдено.",
                                self.mib,
                                format!("{:.1}", t.as_secs_f32()).replace('.', ",")
                            ),
                            false,
                        ),
                        Err(Failure::Cancelled) => (
                            "Остановлено. Сохранены только завершённые измерения.".into(),
                            false,
                        ),
                        Err(e) => (e.to_string(), true),
                    });
                    self.run = None;
                    break;
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.outcome = Some(("Поток тестирования прерван.".into(), true));
                    self.run = None;
                    break;
                }
            }
        }
    }
    pub fn report(&self) -> String {
        let mut s = format!(
            "{}\r\nУровень\tРабочий набор, Б\tЧтение, ГиБ/с\tЗапись, ГиБ/с\tКопирование, ГиБ/с\tЗадержка, нс\r\n",
            self.configuration
        );
        for r in &self.rows {
            s += &format!(
                "{}\t{}\t{:.2}\t{:.2}\t{:.2}\t{:.2}\r\n",
                r.level, r.bytes, r.read, r.write, r.copy, r.latency
            )
            .replace('.', ",");
        }
        if let Some((end, _)) = &self.outcome {
            s += end;
        } else if self.run.is_some() {
            s += "Тест выполняется";
        }
        s
    }
    pub fn show(&mut self, ui: &mut Ui) {
        self.poll();
        ui.heading("Память и кэш");
        ui.label("Измерьте скорость и задержку на одном ядре, затем проверьте, что записанные данные читаются без изменений.");
        let running = self.run.is_some();
        ui.add_space(6.);
        ui.add_enabled_ui(!running, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut self.mode, Mode::Quick, "Быстрый");
                ui.selectable_value(&mut self.mode, Mode::Extended, "Расширенный");
                egui::ComboBox::from_id_salt("test-working-set")
                    .selected_text(format!("{} МиБ", self.mib))
                    .show_ui(ui, |ui| {
                        for n in [64, 128, 256, 512, 1024] {
                            ui.selectable_value(&mut self.mib, n, format!("{n} МиБ"));
                        }
                    });
            })
        });
        ui.weak(if self.mode == Mode::Quick {
            "3 замера на операцию, 3 шаблона проверки."
        } else {
            "5 замеров на операцию, 8 шаблонов и адресный тест March C−."
        });
        ui.horizontal_wrapped(|ui| {
            if let Some(run) = &self.run {
                let stopping = run.stop.load(Ordering::Relaxed);
                if ui
                    .add_enabled(
                        !stopping,
                        egui::Button::new(if stopping {
                            "Останавливаем…"
                        } else {
                            "Остановить"
                        }),
                    )
                    .clicked()
                {
                    run.stop.store(true, Ordering::Relaxed);
                }
                ui.label(format!("{:.0} с", run.at.elapsed().as_secs_f64()));
            } else if ui
                .button(if self.outcome.is_some() {
                    "Запустить снова"
                } else {
                    "Запустить тест"
                })
                .clicked()
            {
                self.start(ui.ctx().clone());
            }
            if !self.rows.is_empty() || self.outcome.is_some() {
                crate::appearance::copy_button(
                    ui,
                    "copy-memory-test",
                    "Копировать результат",
                    || self.report(),
                );
            }
        });
        if self.run.is_some() {
            ui.add(egui::ProgressBar::new(self.progress).text(&self.phase));
            ui.ctx().request_repaint_after(Duration::from_millis(200));
        }
        if let Some((out, error)) = &self.outcome {
            if *error {
                ui.colored_label(ui.visuals().error_fg_color, out);
            } else {
                ui.strong(out);
            }
        }
        if !self.rows.is_empty() {
            ui.separator();
            ui.weak(&self.configuration);
            if ui.available_width() >= 490. {
                egui::Grid::new("cache-results")
                    .striped(true)
                    .show(ui, |ui| {
                        for label in ["Набор", "Чтение¹", "Запись¹", "Копия¹", "Задержка"]
                        {
                            ui.strong(label);
                        }
                        ui.end_row();
                        for r in &self.rows {
                            ui.label(format!(
                                "{} · {}",
                                r.level,
                                crate::management::format_bytes(r.bytes as f64)
                            ));
                            for x in [r.read, r.write, r.copy] {
                                ui.monospace(format!("{x:.2}").replace('.', ","));
                            }
                            ui.monospace(format!("{:.1} нс", r.latency).replace('.', ","));
                            ui.end_row();
                        }
                    });
                ui.weak("¹ ГиБ/с");
            } else {
                for r in &self.rows {
                    ui.strong(
                        format!(
                            "{} · {}",
                            r.level,
                            crate::management::format_bytes(r.bytes as f64)
                        )
                        .replace('.', ","),
                    );
                    ui.label(
                        format!(
                            "Чтение {:.2} · запись {:.2} · копия {:.2} ГиБ/с\nЗадержка {:.1} нс",
                            r.read, r.write, r.copy, r.latency
                        )
                        .replace('.', ","),
                    );
                }
            }
        }
        egui::CollapsingHeader::new("Как читать результат").show(ui,|ui|{
            ui.label("L1D, L2 и L3 — рабочие наборы в ¾ соответствующего кэша выбранного ядра. Строка «ОЗУ» появляется, когда буфер больше последнего известного кэша. Иначе он подписан «Буфер»: данные могут помещаться в кэше. Неподтверждённые уровни пропускаются.");
            ui.label("После прогрева берётся медиана замеров. Копирование считает полезные байты один раз. Задержка — время одного зависимого обращения к случайной кэш-линии.");
            ui.label("Проверяется выделенный процессу буфер, не вся установленная память. Фоновая нагрузка влияет на результат. Тест можно остановить или оставить работать на другой вкладке.");
        });
    }
}
