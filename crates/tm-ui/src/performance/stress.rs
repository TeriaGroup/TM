use eframe::egui::{self, Ui};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
    },
    time::Duration,
};
use tm_windows::i18n::{fmt_tr, tr};
use tm_windows::performance::{
    Kind, Snapshot, Unit, benchmark,
    stress::{self, Profile, Reading, Target},
};

enum Message {
    Begin(Profile),
    Progress(Reading),
    Status(String),
    Finished(String),
}

fn sequence(
    profiles: &[Profile],
    has_gpu: bool,
    stop: &AtomicBool,
    send: impl Fn(Message),
    mut run: impl FnMut(Profile) -> Result<(), String>,
) {
    let mut completed = 0;
    let mut skipped = 0;
    let mut end = tr("Готово");
    for &profile in profiles {
        if stop.load(Ordering::Relaxed) {
            end = tr("Остановлено");
            break;
        }
        send(Message::Begin(profile));
        if profile.uses_gpu() && !has_gpu {
            skipped += 1;
            send(Message::Status(tr("Пропущен: нет выбранного GPU").into()));
            continue;
        }
        match run(profile) {
            Ok(()) => {
                completed += 1;
                send(Message::Status(tr("Завершён").into()));
            }
            Err(e) => {
                if stop.load(Ordering::Relaxed) {
                    end = tr("Остановлено");
                    send(Message::Status(e));
                } else {
                    end = tr("Прервано из-за ошибки");
                    send(Message::Status(fmt_tr("Ошибка: {0}", &[e.to_string()])));
                }
                break;
            }
        }
    }
    send(Message::Finished(fmt_tr(
        "{0}. Выполнено: {1} из {2} · пропущено: {3}.",
        &[
            end.to_string(),
            completed.to_string(),
            profiles.len().to_string(),
            skipped.to_string(),
        ],
    )));
}
struct Job {
    stop: Arc<AtomicBool>,
    rx: Receiver<Message>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

struct Row {
    profile: Profile,
    status: String,
    reading: Reading,
}
impl Row {
    fn line(&self) -> String {
        let r = self.reading;
        let mut text = format!("{} — {}", self.profile.info().0, self.status);
        if !r.elapsed.is_zero() {
            text.push_str(&fmt_tr(
                " · {0} с",
                &[format!("{:.1}", r.elapsed.as_secs_f64()).replace(
                    '.',
                    if tm_windows::i18n::current() == tm_windows::i18n::Lang::Ru {
                        ","
                    } else {
                        "."
                    },
                )],
            ));
        }
        if let Some(rate) = self.profile.rate(r.count, r.elapsed) {
            text.push_str(&format!(" · {rate}"));
        }
        if let Some(rate) = Profile::Dot.rate(r.cpu_work, r.elapsed) {
            text.push_str(&fmt_tr(" · ЦП: {0}", &[rate]));
        }
        text
    }
}
pub(super) struct Tool {
    profile: Profile,
    series: bool,
    config: stress::Config,
    gpu: String,
    job: Option<Job>,
    settings: String,
    rows: Vec<Row>,
    summary: Option<String>,
}
impl Default for Tool {
    fn default() -> Self {
        Self {
            profile: Profile::default(),
            series: false,
            config: Default::default(),
            gpu: String::new(),
            job: None,
            settings: String::new(),
            rows: Vec::new(),
            summary: None,
        }
    }
}
impl Tool {
    pub fn active(&self) -> bool {
        self.job.is_some()
    }
    pub fn has_report(&self) -> bool {
        !self.settings.is_empty()
    }
    pub fn report(&self) -> String {
        let mut lines = vec![self.settings.clone()];
        lines.extend(self.rows.iter().map(Row::line));
        if let Some(summary) = &self.summary {
            lines.push(summary.clone());
        }
        lines.join("\r\n")
    }
    pub fn cancel(&self) {
        if let Some(j) = &self.job {
            j.stop.store(true, Ordering::Relaxed);
        }
    }
    pub fn poll(&mut self) {
        let Some(job) = &self.job else {
            return;
        };
        loop {
            match job.rx.try_recv() {
                Ok(Message::Begin(profile)) => self.rows.push(Row {
                    profile,
                    status: "Подготовка…".into(),
                    reading: Reading::default(),
                }),
                Ok(Message::Progress(reading)) => {
                    if let Some(row) = self.rows.last_mut() {
                        row.reading = reading;
                        row.status = "Под нагрузкой".into();
                    }
                }
                Ok(Message::Status(status)) => {
                    if let Some(row) = self.rows.last_mut() {
                        row.status = status;
                    }
                }
                Ok(Message::Finished(summary)) => {
                    self.summary = Some(summary);
                    self.job = None;
                    break;
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.summary = Some("Рабочий поток завершился до окончания теста.".into());
                    if let Some(row) = self.rows.last_mut() {
                        row.status = "Прерван".into();
                    }
                    self.job = None;
                    break;
                }
            }
        }
    }
    fn start(&mut self, live: &Snapshot, ctx: egui::Context) {
        if self.active() {
            return;
        }
        let profiles = if self.series {
            Profile::ALL.to_vec()
        } else {
            vec![self.profile]
        };
        let config = self.config;
        let gpu = live
            .resources
            .iter()
            .find(|r| r.kind == Kind::Gpu && r.key == self.gpu);
        let gpu_key = gpu.map(|r| r.key.clone());
        let cpu = live.resources.iter().find(|r| r.kind == Kind::Cpu);
        self.settings = format!(
            "Стресс-тесты TM · {0} · {1} с на тест",
            if self.series {
                tr("вся серия")
            } else {
                self.profile.info().0
            },
            config.seconds
        );
        if profiles.iter().any(|p| p.uses_workers()) {
            self.settings.push_str(&fmt_tr(
                "\nЦП: {0} · рабочих потоков: {1}",
                &[
                    cpu.map_or("—", |r| &r.model).to_string(),
                    config.threads.to_string(),
                ],
            ));
        }
        if profiles.iter().any(|p| p.target() == Target::Memory) {
            self.settings.push_str(&fmt_tr(
                "\nБуфер ОЗУ: {0} МиБ",
                &[config.memory_mib.to_string()],
            ));
        }
        if profiles.iter().any(|p| p.uses_gpu()) {
            self.settings.push_str(&fmt_tr(
                "\nGPU: {0}",
                &[gpu.map_or_else(
                    || tr("недоступен").to_string(),
                    |r| format!("{} ({})", r.model, r.key),
                )],
            ));
        }
        if profiles.iter().any(|p| p.target() == Target::Disk) {
            self.settings.push_str(&fmt_tr(
                "\nТестовый файл: 32 МиБ · {0}",
                &[std::env::temp_dir().display().to_string()],
            ));
        }
        self.rows.clear();
        self.summary = None;
        let stop = Arc::new(AtomicBool::new(false));
        let token = stop.clone();
        let (tx, rx) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("tm-pc-stress".into())
            .spawn(move || {
                let send = |m| {
                    let _ = tx.send(m);
                    ctx.request_repaint();
                };
                sequence(&profiles, gpu_key.is_some(), &token, send, |p| {
                    stress::run(p, config, gpu_key.as_deref(), &token, |r| {
                        send(Message::Progress(r))
                    })
                });
            });
        match thread {
            Ok(_) => self.job = Some(Job { stop, rx }),
            Err(e) => {
                self.summary = Some(fmt_tr("Не удалось запустить тест: {0}", &[e.to_string()]))
            }
        }
    }
    pub fn show(&mut self, ui: &mut Ui, live: &Snapshot, other_busy: bool) {
        self.poll();
        ui.heading(tr("Стресс-тесты ПК"));
        let active = self.active();
        let gpus = || live.resources.iter().filter(|r| r.kind == Kind::Gpu);
        if !active
            && self.gpu.is_empty()
            && let Some(first) = gpus().next()
        {
            self.gpu.clone_from(&first.key);
        }
        ui.add_enabled_ui(!active, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut self.series, false, tr("Один тест"));
                ui.selectable_value(&mut self.series, true, tr("Все по очереди"));
            });
            if self.series {
                let total = Profile::ALL.len() as u32 * self.config.seconds;
                ui.label(fmt_tr("{0} тестов · до {1} мин {2} с под нагрузкой. При ошибке серия остановится. Если до запуска нет GPU, его тесты будут пропущены.", &[Profile::ALL.len().to_string(), (total / 60).to_string(), (total % 60).to_string()]));
            } else {
                egui::ComboBox::from_label("Нагрузка").selected_text(self.profile.info().0)
                    .show_ui(ui, |ui| for p in Profile::ALL { ui.selectable_value(&mut self.profile, p, p.info().0); });
                ui.label(self.profile.info().1);
            }
            ui.horizontal_wrapped(|ui| {
                ui.label(tr("Время на тест"));
                for seconds in stress::Config::DURATIONS {
                    let label = if seconds < 60 { fmt_tr("{0} с", &[seconds.to_string()]) } else { fmt_tr("{0} мин", &[(seconds / 60).to_string()]) };
                    ui.selectable_value(&mut self.config.seconds, seconds, label);
                }
            });
            if self.series || self.profile.uses_workers() {
                ui.add(egui::Slider::new(&mut self.config.threads, 1..=benchmark::parallelism()).text(tr("Рабочие потоки ЦП")));
            }
            if self.series || self.profile.target() == Target::Memory {
                ui.horizontal_wrapped(|ui| {
                    ui.label(tr("Буфер ОЗУ"));
                    for mib in stress::Config::SIZES {
                        ui.selectable_value(&mut self.config.memory_mib, mib, fmt_tr("{0} МиБ", &[mib.to_string()]));
                    }
                });
                ui.weak(tr("Буфер общий для всех потоков. Лимит — четверть доступной ОЗУ на момент запуска теста."));
            }
            if self.series || self.profile.uses_gpu() {
                egui::ComboBox::from_label(tr("Видеокарта"))
                    .selected_text(gpus().find(|r| r.key == self.gpu).map_or(tr("GPU недоступен"), |r| &r.model))
                    .show_ui(ui, |ui| for r in gpus() { ui.selectable_value(&mut self.gpu, r.key.clone(), format!("{} · {}", r.title, r.model)); });
            }
            if self.series || self.profile.target() == Target::Disk {
                ui.weak(fmt_tr("Временный файл 32 МиБ: {0}. Удаляется после теста. В скорость входит сверка прочитанных данных.", &[std::env::temp_dir().display().to_string()]));
            }
        });
        if let Some(job) = &self.job {
            let stopping = job.stop.load(Ordering::Relaxed);
            if ui
                .add_enabled(
                    !stopping,
                    egui::Button::new(if stopping {
                        tr("Остановка…")
                    } else {
                        tr("Остановить тест")
                    }),
                )
                .clicked()
            {
                self.cancel();
            }
            if let Some(row) = self.rows.last() {
                let progress = row.reading.elapsed.as_secs_f32() / self.config.seconds as f32;
                let total = if self.series { Profile::ALL.len() } else { 1 };
                ui.add(egui::ProgressBar::new(progress.min(1.)).text(fmt_tr(
                    "{0} из {1} · {2}",
                    &[
                        self.rows.len().to_string(),
                        total.to_string(),
                        row.profile.info().0.to_string(),
                    ],
                )));
            }
            let cpu = live
                .resources
                .iter()
                .find(|r| r.kind == Kind::Cpu)
                .and_then(super::cpu_package_temp);
            let gpu = gpus()
                .find(|r| r.key == self.gpu)
                .and_then(|r| r.diagnostics.get("gpu-temp"))
                .and_then(|s| s.series.value);
            ui.label(fmt_tr(
                "ЦП: {0} · GPU: {1} · снимок {2} с назад",
                &[
                    Unit::Celsius.format(cpu),
                    Unit::Celsius.format(gpu),
                    live.at.elapsed().as_secs().to_string(),
                ],
            ));
            ui.ctx().request_repaint_after(Duration::from_millis(200));
        } else {
            let ready =
                self.series || !self.profile.uses_gpu() || gpus().any(|r| r.key == self.gpu);
            if tm_fluent::accent_button(
                ui,
                if self.series {
                    tr("Запустить серию")
                } else {
                    tr("Запустить тест")
                },
                !other_busy && ready,
            )
            .clicked()
            {
                self.start(live, ui.ctx().clone());
            }
            if other_busy {
                ui.weak(tr("Дождитесь окончания другого теста."));
            }
        }
        if self.has_report() {
            ui.separator();
            ui.strong(tr("Результаты запуска"));
            ui.label(&self.settings);
            for row in &self.rows {
                ui.label(row.line());
            }
            if let Some(summary) = &self.summary {
                ui.strong(summary);
            }
            crate::appearance::copy_button(
                ui,
                "pc-stress-report",
                tr("Копировать отчёт"),
                || self.report(),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::performance::{
        Performance,
        regression::{resource, sample},
    };
    #[test]
    fn series_preserves_order_skips_absent_gpu_and_stops_at_first_error() {
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let mut tool = Tool {
            job: Some(Job {
                rx,
                stop: stop.clone(),
            }),
            ..Default::default()
        };
        let mut calls = Vec::new();
        sequence(
            &[
                Profile::Primes,
                Profile::Render,
                Profile::Dot,
                Profile::Random,
            ],
            false,
            &stop,
            |e| tx.send(e).unwrap(),
            |p| {
                calls.push(p);
                if p == Profile::Dot {
                    tx.send(Message::Progress(Reading {
                        elapsed: Duration::from_secs(1),
                        count: 2_000_000_000,
                        cpu_work: 0,
                    }))
                    .unwrap();
                    return Err("контрольная сумма".into());
                }
                Ok(())
            },
        );
        tool.poll();
        assert!(!tool.active());
        assert_eq!(calls, [Profile::Primes, Profile::Dot]);
        assert_eq!(tool.rows.len(), 3);
        let report = tool.report();
        for expected in [
            "Пропущен",
            "2.00 Гфлопс",
            "Ошибка: контрольная сумма",
            "Выполнено: 1 из 4",
        ] {
            assert!(report.contains(expected), "{report}");
        }
    }
    #[test]
    fn cancellation_before_first_job_starts_no_work() {
        let (tx, rx) = mpsc::channel();
        let mut tool = Tool {
            job: Some(Job {
                rx,
                stop: Default::default(),
            }),
            ..Default::default()
        };
        tool.cancel();
        sequence(
            &Profile::ALL,
            true,
            &tool.job.as_ref().unwrap().stop,
            |m| tx.send(m).unwrap(),
            |_| panic!("cancelled job started"),
        );
        tool.poll();
        assert!(!tool.active() && tool.rows.is_empty());
        assert!(tool.report().contains("Остановлено. Выполнено: 0 из 13"));
    }
    #[test]
    fn palette_routes_to_cpu_stress_and_start_requires_an_idle_benchmark() {
        let cpu = resource("cpu", Kind::Cpu);
        let s = sample(
            std::time::Instant::now(),
            vec![cpu, resource("ram", Kind::Memory)],
        );
        let mut p = Performance::default();
        p.ingest(s.clone());
        let dest = crate::shell::Destination::Stress;
        assert!(!p.open_device("ram", dest));
        assert!(p.open_device("cpu", dest));
        assert_eq!(
            p.lab.selected(Kind::Cpu),
            crate::performance::lab::Tab::Stress
        );
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let frame = |tool: &mut Tool, busy| {
            let output = ctx.run(Default::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| tool.show(ui, &s, busy));
            });
            output
                .platform_output
                .accesskit_update
                .unwrap()
                .nodes
                .into_iter()
                .find(|(_, n)| n.label() == Some("Запустить тест"))
                .unwrap()
                .1
                .is_disabled()
        };
        assert!(frame(&mut p.stress, true));
        assert!(!frame(&mut p.stress, false));
        p.stress.profile = Profile::Render;
        assert!(frame(&mut p.stress, false));
    }
}
