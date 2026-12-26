mod scenarios;
#[cfg(test)]
mod tests;
mod trial;
pub(super) use scenarios::Test;

use self::trial::{Finish, MIB, SIZES, Settings, Trial, number, title};
use eframe::egui::{self, Ui};
use std::{
    collections::VecDeque,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
    },
    time::{Duration, Instant},
};
use tm_windows::i18n::tr;
use tm_windows::performance::{
    Resource, Unit,
    benchmark::{self, Failure, Mode, Operation, Placement, Update},
    format_cache_capacity,
};

enum Message {
    Placed(Placement),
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
#[derive(Default)]
pub(super) struct Bench {
    scenarios: scenarios::Scenarios,
    run: Option<Run>,
    settings: Settings,
    current: Option<Trial>,
    // Only completed trials are eligible as a reference. Keep the current (even partial) run separate.
    history: VecDeque<Trial>,
    available: Option<(Instant, Option<u64>)>,
}
impl Bench {
    pub(super) fn select(&mut self, test: Test) {
        if self.ongoing().is_none() {
            self.scenarios.test = test;
        }
    }
    pub fn has_report(&self) -> bool {
        if self.scenarios.test != Test::Standard {
            return self.scenarios.has_report();
        }
        self.current.is_some()
    }
    pub(super) fn ongoing(&self) -> Option<&str> {
        if let Some(phase) = self.scenarios.ongoing() {
            return Some(phase);
        }
        let r = self.run.as_ref()?;
        Some(if r.stop.load(Ordering::Relaxed) {
            tr("Остановка…")
        } else {
            &self.current.as_ref()?.phase
        })
    }
    fn reference(&self) -> Option<&Trial> {
        self.history
            .iter()
            .find(|p| self.current.as_ref().is_some_and(|t| t.comparable(p)))
    }
    pub fn report(&self) -> String {
        if self.scenarios.test != Test::Standard {
            return self.scenarios.report();
        }
        self.current
            .as_ref()
            .map(|t| t.report(self.reference()))
            .unwrap_or_default()
    }
    fn start(&mut self, ctx: egui::Context) {
        if self.run.is_some() || self.scenarios.ongoing().is_some() {
            return;
        }
        let settings = self.settings;
        let preferred = self
            .current
            .as_ref()
            .and_then(|t| t.cpu)
            .or_else(|| self.history.front().and_then(|t| t.cpu));
        let id = self.current.as_ref().map_or(1, |t| t.id + 1);
        if let Some(previous) = self.current.take().filter(Trial::completed) {
            self.history.push_front(previous);
            self.history.truncate(5);
        }
        self.current = Some(Trial::new(settings, id));
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let token = stop.clone();
        let at = Instant::now();
        match std::thread::Builder::new()
            .name("memory-cache-test".into())
            .spawn(move || {
                let result = benchmark::run_threaded(
                    settings.mode,
                    settings.mib,
                    settings.threads,
                    preferred,
                    &token,
                    |cpu| {
                        let _ = tx.send(Message::Placed(cpu));
                    },
                    |e| {
                        let _ = tx.send(Message::Step(e));
                        ctx.request_repaint();
                    },
                );
                let _ = tx.send(Message::End(result, at.elapsed()));
                ctx.request_repaint();
            }) {
            Ok(_) => self.run = Some(Run { stop, rx, at }),
            Err(e) => self.interrupted(format!("Не удалось запустить рабочий поток: {e}")),
        }
    }
    fn interrupted(&mut self, message: String) {
        let elapsed = self.run.as_ref().map_or(Duration::ZERO, |r| r.at.elapsed());
        if let Some(t) = &mut self.current {
            t.end = Some((Finish::Failed(message), elapsed));
        }
        self.run = None;
    }
    pub(super) fn poll(&mut self) {
        self.scenarios.poll();
        let (Some(run), Some(t)) = (&self.run, &mut self.current) else {
            return;
        };
        loop {
            match run.rx.try_recv() {
                Ok(Message::Placed(p)) => {
                    t.cpu = p.cpu;
                    t.caches = p.caches;
                }
                Ok(Message::Step(Update::Reading {
                    level,
                    bytes,
                    operation,
                    value,
                })) => t.reading(level, bytes, operation, value),
                Ok(Message::Step(Update::Measurement(_))) => {}
                Ok(Message::Step(Update::Progress {
                    phase,
                    completed,
                    total,
                })) => {
                    t.phase = phase;
                    t.steps = (completed, total);
                }
                Ok(Message::End(result, duration)) => {
                    t.end = Some((result.into(), duration));
                    self.run = None;
                    break;
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.interrupted("Рабочий поток завершился до окончания теста.".into());
                    break;
                }
            }
        }
    }
    pub fn show(&mut self, ui: &mut Ui, memory: &Resource, frozen: bool) {
        self.poll();
        ui.add_enabled_ui(self.ongoing().is_none(), |ui| {
            ui.horizontal_wrapped(|ui| {
                for kind in [Test::Standard, Test::Scaling, Test::Hash] {
                    tm_fluent::tab(ui, &mut self.scenarios.test, kind, kind.title());
                }
            })
        });
        if self.scenarios.test != Test::Standard {
            self.scenarios.show(ui, &mut self.settings.mib);
            return;
        }
        ui.heading(tr("Скорость памяти и кэша"));
        if let Some((_, rate)) = memory.details.iter().find(|(k, _)| k == "Скорость") {
            ui.label(format!("Настройка модулей: {rate} (SMBIOS). Тест измеряет чтение, запись и копирование в ГиБ/с, задержку — в нс."));
        } else {
            ui.label("Тест измеряет чтение, запись и копирование в ГиБ/с, задержку — в нс.");
        }
        if frozen {
            ui.weak("Графики зафиксированы. Тест использует текущую память компьютера.");
        }
        let idle = self.run.is_none();
        if idle
            && self
                .available
                .is_none_or(|(t, _)| t.elapsed() >= Duration::from_secs(2))
        {
            self.available = Some((Instant::now(), benchmark::available_bytes()));
        }
        let available = self.available.and_then(|(_, v)| v);
        let placement_cache = self
            .current
            .as_ref()
            .and_then(|t| t.caches.into_iter().flatten().max());
        ui.add_enabled_ui(idle, |ui| {
            let available_threads = benchmark::parallelism();
            ui.horizontal_wrapped(|ui| {
                ui.strong("Потоки");
                tm_fluent::tab(ui, &mut self.settings.threads, 1, "Однопоточный");
                ui.add_enabled_ui(available_threads > 1, |ui| {
                    tm_fluent::tab(ui, &mut self.settings.threads, available_threads.max(2), &format!("Многопоточный · {available_threads}"));
                });
            });
            ui.weak(if self.settings.threads > 1 {
                "Потоки делят один буфер. Скорость суммарная, задержка — на одно обращение под нагрузкой."
            } else {"Измерение на одном рабочем потоке."});
            ui.horizontal_wrapped(|ui| {
                for mode in [Mode::Speed, Mode::Quick, Mode::Extended] {
                    tm_fluent::tab(ui, &mut self.settings.mode, mode, title(mode));
                }
            });
            ui.weak(match self.settings.mode {
                Mode::Speed => "Три замера на операцию, без проверки целостности.",
                Mode::Quick => {
                    "Три замера на операцию, затем три шаблона проверки выделенного буфера."
                }
                Mode::Extended => {
                    "Пять замеров на операцию, восемь шаблонов и адресный тест March C−."
                }
            });
            ui.horizontal_wrapped(|ui| {
                egui::ComboBox::from_label("Размер буфера")
                    .selected_text(format!("{} МиБ", self.settings.mib))
                    .show_ui(ui, |ui| {
                        for n in SIZES {
                            ui.selectable_value(&mut self.settings.mib, n, format!("{n} МиБ"));
                        }
                    });
                if let Some(n) = available {
                    ui.weak(format!(
                        "Доступно перед запуском: {}",
                        crate::management::format_bytes(n as f64)
                    ));
                }
            });
        });
        if let Some(cache) = placement_cache.or(memory.diagnostics.largest_data_cache)
            && self.settings.mib * MIB <= cache
        {
            let context = if placement_cache.is_some() {
                "опорного ЦП последнего замера"
            } else {
                "по данным топологии Windows"
            };
            ui.label(format!(
                "Буфер может поместиться в кэше. Наибольший кэш {context}: {}.",
                Unit::Bytes.format(Some(cache as f64))
            ));
            if idle
                && let Some(n) = self.settings.ram_size(cache, available)
                && ui
                    .button(format!("Выбрать {n} МиБ для замера ОЗУ"))
                    .clicked()
            {
                self.settings.mib = n;
            }
        }
        let fits = benchmark::fits(self.settings.mib, available);
        if idle && !fits {
            ui.label(if available.is_none() {
                "Не удалось узнать объём доступной ОЗУ."
            } else {
                "Для теста можно занять не более четверти доступной ОЗУ."
            });
            if let Some(n) = SIZES
                .into_iter()
                .rev()
                .find(|&n| benchmark::fits(n, available))
                && ui.button(format!("Выбрать {n} МиБ")).clicked()
            {
                self.settings.mib = n;
            }
        }
        ui.horizontal_wrapped(|ui| {
            if let Some(run) = &self.run {
                let stopping = run.stop.load(Ordering::Relaxed);
                if ui
                    .add_enabled(
                        !stopping,
                        egui::Button::new(if stopping {
                            tr("Остановка…")
                        } else {
                            tr("Остановить")
                        }),
                    )
                    .clicked()
                {
                    run.stop.store(true, Ordering::Relaxed);
                }
                ui.label(format!(
                    "Прошло {} с",
                    number(run.at.elapsed().as_secs_f64(), 1)
                ));
            } else if tm_fluent::accent_button(
                ui,
                if self.current.is_some() {
                    tr("Запустить снова")
                } else {
                    tr("Запустить тест")
                },
                fits,
            )
            .clicked()
            {
                self.start(ui.ctx().clone());
            }
            if self.has_report() {
                crate::appearance::copy_button(
                    ui,
                    "copy-memory-test",
                    "Копировать результат",
                    || self.report(),
                );
            }
        });
        if let Some(t) = &self.current {
            ui.separator();
            ui.strong(t.configuration());
            if self.run.is_some() {
                let (n, total) = t.steps;
                let progress = n as f32 / total.max(1) as f32;
                let text = if total == 0 {
                    t.phase.clone()
                } else {
                    format!("Шаг {} из {total} · {}", (n + 1).min(total), t.phase)
                };
                let bar = ui.add(egui::ProgressBar::new(progress).text(&text));
                ui.ctx()
                    .accesskit_node_builder(bar.id, |n| n.set_label(text));
                ui.ctx().request_repaint_after(Duration::from_millis(200));
            } else if matches!(t.end, Some((Finish::Failed(_), _))) {
                ui.colored_label(ui.visuals().error_fg_color, t.status());
            } else {
                ui.label(t.status());
            }
            results(ui, t, self.reference());
        }
        self.compare_threads(ui);
        if !self.history.is_empty() {
            egui::CollapsingHeader::new(format!(
                "Предыдущие успешные замеры ({})",
                self.history.len()
            ))
            .show(ui, |ui| {
                for trial in &self.history {
                    ui.push_id(trial.id, |ui| {
                        ui.strong(trial.configuration());
                        results(ui, trial, None);
                        crate::appearance::copy_button(
                            ui,
                            ("previous", trial.id),
                            "Копировать этот замер",
                            || trial.report(None),
                        );
                    });
                }
            });
        }
        egui::CollapsingHeader::new("Как сравнивать результаты").show(ui,|ui|{
            ui.label("Результат — медиана после прогрева. TM сравнивает прогоны с тем же числом потоков, размером буфера и режимом. В однопоточном тесте учитывается привязка к логическому ЦП.");
            ui.label("Чтение, запись и копирование: больше — быстрее. Копирование считает полезные байты один раз. Задержка: меньше — быстрее; это время одного зависимого обращения к случайной кэш-линии.");
            ui.label("Наборы L1D/L2/L3 занимают ¾ объёма соответствующего кэша опорного ЦП. В многопоточном режиме это общий размер набора; Windows распределяет потоки по ядрам. Проверка целостности проходит отдельно после измерения скорости.");
        });
    }
    fn compare_threads(&self, ui: &mut Ui) {
        let trials = self.current.iter().chain(&self.history).filter(|t| {
            t.completed()
                && t.settings.mode == self.settings.mode
                && t.settings.mib == self.settings.mib
        });
        let single = trials.clone().find(|t| t.settings.threads == 1);
        let multi = trials.clone().find(|t| t.settings.threads > 1);
        let (Some(single), Some(multi)) = (single, multi) else {
            return;
        };
        let (Some(a), Some(b)) = (single.buffer(), multi.buffer()) else {
            return;
        };
        ui.separator();
        ui.strong(format!(
            "Один и несколько потоков · {} МиБ",
            self.settings.mib
        ));
        ui.weak("Последние завершённые тесты в выбранном режиме. В обоих случаях указан общий размер буфера.");
        egui::Grid::new("bench-compare-threads")
            .striped(true)
            .show(ui, |ui| {
                ui.label("Операция");
                ui.strong(format!("1 поток · №{}", single.id));
                ui.strong(format!("{} пот. · №{}", multi.settings.threads, multi.id));
                ui.end_row();
                for op in Operation::ALL {
                    ui.label(format!("{}, {}", op.label(), unit(op)));
                    ui.monospace(a.value(op));
                    ui.monospace(b.value(op));
                    ui.end_row();
                }
            });
    }
}
fn results(ui: &mut Ui, t: &Trial, previous: Option<&Trial>) {
    if t.rows.is_empty() {
        return;
    }
    let multi = t.settings.threads > 1;
    let wide = ui.available_width() >= if multi { 770. } else { 670. };
    ui.weak("В обзоре ЦП указан суммарный кэш. Для строк L1D, L2 и L3 тест берёт ¾ одного кэша опорного ЦП. L1D — только кэш данных.");
    if multi {
        ui.weak("Потоки делят буфер. Даже в строке L2 часть одного потока может поместиться в L1. Скорость указана для всех потоков вместе.");
    }
    if wide {
        egui::Grid::new(("bench-results", t.id))
            .striped(true)
            .min_col_width(
                (ui.available_width() / if multi { 8. } else { 7. } - 14.).clamp(48., 140.),
            )
            .spacing([12., 5.])
            .show(ui, |ui| {
                ui.strong("Набор");
                ui.strong("Кэш ЦП");
                ui.strong("Буфер теста");
                if multi {
                    ui.strong("≈ на поток");
                }
                for op in Operation::ALL {
                    ui.strong(format!("{}\n{}", op.label(), unit(op)));
                }
                ui.end_row();
                for row in &t.rows {
                    ui.strong(row.level);
                    ui.label(
                        t.cache_capacity(row)
                            .map_or_else(|| "—".into(), |v| format_cache_capacity(v as u64)),
                    );
                    ui.label(Unit::Bytes.format(Some(row.bytes as f64)));
                    if multi {
                        ui.label(
                            Unit::Bytes.format(Some(row.bytes as f64 / t.settings.threads as f64)),
                        );
                    }
                    for op in Operation::ALL {
                        ui.monospace(row.value(op));
                    }
                    ui.end_row();
                }
            });
    } else {
        for row in &t.rows {
            ui.horizontal_wrapped(|ui| {
                ui.strong(row.level);
                if let Some(bytes) = t.cache_capacity(row) {
                    ui.label(format!("Кэш ЦП: {}", format_cache_capacity(bytes as u64)));
                }
                ui.label(format!(
                    "Буфер теста: {}",
                    Unit::Bytes.format(Some(row.bytes as f64))
                ));
                if multi {
                    ui.label(format!(
                        "≈ {} на поток",
                        Unit::Bytes.format(Some(row.bytes as f64 / t.settings.threads as f64))
                    ));
                }
            });
            ui.horizontal_wrapped(|ui| {
                for op in Operation::ALL {
                    ui.label(format!("{}: {} {}", op.label(), row.value(op), unit(op)));
                }
            });
        }
    }
    if let Some(p) = previous {
        ui.strong(format!("Основной буфер к замеру №{}", p.id));
        ui.horizontal_wrapped(|ui| {
            for op in Operation::ALL {
                if let Some(delta) = t.difference(p, op) {
                    ui.label(format!("{}: {delta}", op.label()));
                }
            }
        });
        ui.weak("Для задержки снижение означает улучшение.");
    }
}
fn unit(op: Operation) -> &'static str {
    if op == Operation::Latency {
        "нс"
    } else {
        "ГиБ/с"
    }
}
