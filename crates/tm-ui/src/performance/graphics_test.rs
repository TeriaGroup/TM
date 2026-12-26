mod soak;
use eframe::egui::{self, Ui};
use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, TryRecvError},
    },
    time::{Duration, Instant},
};
use tm_windows::i18n::tr;
use tm_windows::performance::{
    Kind, Resource, Snapshot, Unit,
    scene_bench::{self, Stage, Update, soak as stress},
};

struct Trial {
    hardware: Vec<(String, String)>,
    phase: String,
    readings: Vec<(Stage, f64)>,
    score: Option<f64>,
    soak: Option<soak::Record>,
}
impl Trial {
    fn new(gpu: &Resource, s: &Snapshot) -> Self {
        let cpu = s
            .resources
            .iter()
            .find(|r| r.kind == Kind::Cpu)
            .map(|r| r.model.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("—");
        let ram = s
            .resources
            .iter()
            .find(|r| r.kind == Kind::Memory)
            .and_then(|r| r.series.iter().find(|m| m.key == "used"))
            .and_then(|m| m.limit);
        let mut hardware = vec![
            ("ЦП".into(), cpu.into()),
            ("ОЗУ (доступно системе)".into(), Unit::Bytes.format(ram)),
            ("Адаптер DXGI".into(), gpu.key.clone()),
        ];
        let mut driver = gpu
            .details
            .iter()
            .filter(|(k, _)| {
                matches!(
                    k.as_str(),
                    "Версия драйвера Windows" | "Драйвер NVIDIA" | "Драйвер AMD"
                )
            })
            .peekable();
        if driver.peek().is_none() {
            hardware.push(("Драйвер".into(), "—".into()));
        }
        hardware.extend(driver.cloned());
        hardware.extend(
            gpu.details
                .iter()
                .filter(|(k, _)| k == "Модель драйвера")
                .cloned(),
        );
        Self {
            hardware,
            phase: "Подготовка сцены и шейдеров…".into(),
            readings: vec![],
            score: None,
            soak: None,
        }
    }
    fn report(&self) -> String {
        let preset = if self.soak.is_some() {
            stress::NAME
        } else {
            scene_bench::PRESET
        };
        let mut text = format!("{preset}\n{}\n", self.phase);
        if let Some(soak) = &self.soak {
            soak.append_report(&mut text);
        }
        for (k, v) in &self.hardware {
            crate::export::tsv_line(&mut text, [k, v]);
        }
        for &(stage, v) in &self.readings {
            crate::export::tsv_line(&mut text, [stage.label(), &format!("{v:.2}"), stage.unit()]);
        }
        if let Some(score) = self.score {
            text += &format!("TM 3D v1 (100 × совместный FPS)\t{score:.0}\n");
        }
        text
    }
}
enum Message {
    Step(Update),
    Soak(stress::Progress),
    End(Result<Option<f64>, String>),
}
struct Job {
    key: String,
    stop: Arc<AtomicBool>,
    rx: Receiver<Message>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}
#[derive(Default)]
pub(super) struct Tool {
    job: Option<Job>,
    trials: BTreeMap<String, Trial>,
    stress_mode: bool,
    config: stress::Config,
    sensor_rx: Option<Receiver<Snapshot>>,
    sensor_request: Option<Instant>,
}
impl Tool {
    pub fn active(&self) -> Option<&str> {
        self.job.as_ref().map(|j| j.key.as_str())
    }
    pub fn cancel(&self) {
        if let Some(j) = &self.job {
            j.stop.store(true, Ordering::Relaxed);
        }
    }
    pub fn report(&self, key: &str) -> Option<String> {
        self.trials.get(key).map(Trial::report)
    }
    pub fn has_report(&self, key: &str) -> bool {
        self.trials.contains_key(key)
    }
    fn start(&mut self, gpu: &Resource, s: &Snapshot, ctx: egui::Context) {
        if self.job.is_some() {
            return;
        }
        let key = gpu.key.clone();
        let trial = self
            .trials
            .entry(key.clone())
            .insert_entry(Trial::new(gpu, s))
            .into_mut();
        let config = self.stress_mode.then_some(self.config);
        trial.soak = config.map(soak::Record::new);
        if config.is_some() && !gpu.model.is_empty() {
            trial.hardware.push(("GPU".into(), gpu.model.clone()));
        }
        self.sensor_rx = None;
        self.sensor_request = None;
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let token = stop.clone();
        let target = key.clone();
        match std::thread::Builder::new()
            .name("tm-3d-benchmark".into())
            .spawn(move || {
                let result = if let Some(config) = config {
                    stress::run(&target, config, &token, |p| {
                        let _ = tx.send(Message::Soak(p));
                        ctx.request_repaint();
                    })
                    .map(|()| None)
                } else {
                    scene_bench::run(&target, &token, |step| {
                        let _ = tx.send(Message::Step(step));
                        ctx.request_repaint();
                    })
                    .map(Some)
                };
                let _ = tx.send(Message::End(result));
                ctx.request_repaint();
            }) {
            Ok(_) => self.job = Some(Job { key, stop, rx }),
            Err(e) => trial.phase = format!("Не удалось запустить тест: {e}"),
        }
    }
    pub fn observe(&mut self, s: &Snapshot) {
        // The system sample and the end of a trial can arrive in the same UI update.
        self.poll();
        if let Some(job) = &self.job
            && let Some(record) = self.trials.get_mut(&job.key).and_then(|t| t.soak.as_mut())
        {
            record.observe(s, &job.key);
        }
    }
    pub fn paused_samples(&mut self, worker: &crate::worker::Worker, paused: bool) {
        if !paused
            || !self
                .active()
                .is_some_and(|key| self.trials[key].soak.is_some())
        {
            self.sensor_rx = None;
            self.sensor_request = None;
            return;
        }
        if let Some(rx) = &self.sensor_rx {
            match rx.try_recv() {
                Ok(s) => {
                    self.observe(&s);
                    self.sensor_rx = None;
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => self.sensor_rx = None,
            }
        }
        let now = Instant::now();
        if self
            .sensor_request
            .is_none_or(|at| now.duration_since(at) >= Duration::from_secs(1))
        {
            self.sensor_rx = worker.hardware_sample();
            self.sensor_request = Some(now);
        }
    }
    pub fn poll(&mut self) {
        let Some(job) = &self.job else {
            return;
        };
        let t = self.trials.get_mut(&job.key).expect("active GPU trial");
        loop {
            match job.rx.try_recv() {
                Ok(Message::Step(Update::Adapter {
                    name,
                    dedicated,
                    shared,
                })) => {
                    t.hardware.push(("GPU".into(), name));
                    t.hardware.push((
                        "Выделенная видеопамять DXGI".into(),
                        Unit::Bytes.format(Some(dedicated as f64)),
                    ));
                    t.hardware.push((
                        "Лимит общей памяти DXGI".into(),
                        Unit::Bytes.format(Some(shared as f64)),
                    ));
                }
                Ok(Message::Step(Update::Phase(stage))) => t.phase = stage.label().into(),
                Ok(Message::Step(Update::Reading(stage, v))) => t.readings.push((stage, v)),
                Ok(Message::Soak(p)) => {
                    if let Some(soak) = &mut t.soak {
                        soak.progress = p;
                        t.phase = if p.allocated_bytes < p.target_bytes {
                            "Подготовка пула VRAM"
                        } else {
                            "Нагрузка 4K и сверка VRAM"
                        }
                        .into();
                    }
                }
                Ok(Message::End(outcome)) => {
                    match outcome {
                        Ok(score) => {
                            t.score = score;
                            t.phase = if t.soak.is_some() {
                                "Тест завершён · несовпадений в проверенных данных не обнаружено"
                            } else {
                                "Тест завершён"
                            }
                            .into();
                        }
                        Err(e) => t.phase = e,
                    }
                    self.job = None;
                    break;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    t.phase = "Рабочий поток завершился до окончания теста.".into();
                    self.job = None;
                    break;
                }
            }
        }
    }
    pub fn show(&mut self, ui: &mut Ui, key: &str, live: &Snapshot, other_busy: bool) {
        ui.heading(tr("3D-тест системы"));
        ui.add_enabled_ui(self.job.is_none(), |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut self.stress_mode, false, tr("Быстрый тест"));
                ui.selectable_value(&mut self.stress_mode, true, tr("Нагрузка и VRAM"));
            })
        });
        if self.stress_mode {
            ui.label(stress::NAME);
            ui.add_enabled_ui(self.job.is_none(), |ui| {
                soak::settings(ui, &mut self.config)
            });
        } else {
            ui.label(scene_bench::PRESET);
            ui.weak("ЦП рассчитывает движение объектов. GPU рисует текстурированную сцену с 16 источниками света. Финальный замер включает расчёт, передачу координат и завершение отрисовки пакетами по 8 кадров. Сцена рисуется вне экрана, без VSync.");
            ui.weak("Для визуальной проверки на артефакты выберите «Нагрузка и VRAM».");
        }
        let gpu = live
            .resources
            .iter()
            .find(|r| r.kind == Kind::Gpu && r.key == key);
        if self.active() == Some(key) {
            let stopping = self
                .job
                .as_ref()
                .is_some_and(|r| r.stop.load(Ordering::Relaxed));
            if ui
                .add_enabled(
                    !stopping,
                    egui::Button::new(if stopping {
                        tr("Остановка…")
                    } else {
                        tr("Остановить 3D-тест")
                    }),
                )
                .clicked()
            {
                self.cancel();
            }
        } else {
            if ui
                .add_enabled(
                    gpu.is_some() && self.job.is_none() && !other_busy,
                    egui::Button::new(if self.stress_mode {
                        tr("Запустить нагрузку и проверку VRAM")
                    } else {
                        tr("Запустить 3D-тест")
                    }),
                )
                .clicked()
                && let Some(gpu) = gpu
            {
                self.start(gpu, live, ui.ctx().clone());
            }
            if gpu.is_none() {
                ui.weak("Выбранный GPU больше не присутствует в текущем снимке.");
            } else if other_busy || self.job.is_some() {
                ui.weak("Дождитесь окончания текущего теста или остановите его.");
            }
        }
        let Some(t) = self.trials.get(key) else {
            return;
        };
        ui.separator();
        ui.strong(&t.phase);
        if let Some(record) = &t.soak {
            ui.label(stress::NAME);
            record.show(ui);
        }
        if let Some(score) = t.score {
            ui.heading(format!("{score:.0} баллов TM 3D"));
            ui.weak("100 баллов за каждый кадр/с в совместном тесте. Сравнивайте результаты одного пресета TM 3D v1.");
        }
        for &(stage, v) in &t.readings {
            ui.horizontal_wrapped(|ui| {
                ui.label(stage.label());
                ui.strong(format!("{v:.2} {}", stage.unit()));
                if matches!(stage, Stage::Gpu | Stage::Combined) {
                    ui.weak(format!("{:.2} мс/кадр", 1000. / v));
                }
            });
        }
        if t.soak.is_none() {
            ui.weak("ЦП: один поток, четыре шага симуляции за обновление. Рендеринг и копирование измерены таймером GPU. Копирование между двумя текстурами по 64 МиБ учитывает полезные байты; на встроенном GPU может использоваться системная память.");
        }
        ui.collapsing(
            "Оборудование и драйвер этого замера",
            |ui| {
                for (k, v) in &t.hardware {
                    ui.label(format!("{k}: {v}"));
                }
            },
        );
        if ui.button(tr("Копировать отчёт 3D-теста")).clicked() {
            ui.ctx().copy_text(t.report());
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
    use std::time::Instant;
    #[test]
    fn gpu_route_and_start_button_respect_the_selected_device_and_other_benchmarks() {
        let gpu = resource("gpu-second", Kind::Gpu);
        let s = sample(
            Instant::now(),
            vec![
                resource("gpu-first", Kind::Gpu),
                gpu.clone(),
                resource("ram", Kind::Memory),
            ],
        );
        let mut p = Performance::default();
        p.ingest(s.clone());
        assert!(!p.open_device("ram", crate::shell::Destination::GraphicsTest));
        assert!(p.open_device(&gpu.key, crate::shell::Destination::GraphicsTest));
        assert_eq!(p.selected, gpu.key);
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut frame = |blocked, events| {
            ctx.run(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default()
                        .show(ctx, |ui| p.graphics_test.show(ui, &gpu.key, &s, blocked));
                },
            )
            .platform_output
            .accesskit_update
            .unwrap()
        };
        frame(true, vec![]);
        let button = |tree: &egui::accesskit::TreeUpdate| {
            tree.nodes
                .iter()
                .find(|(_, n)| n.label() == Some("Запустить 3D-тест"))
                .map(|(i, n)| (*i, n.is_disabled()))
                .unwrap()
        };
        let (id, disabled) = button(&frame(true, vec![]));
        assert!(disabled);
        frame(
            true,
            vec![egui::Event::AccessKitActionRequest(
                egui::accesskit::ActionRequest {
                    target: id,
                    action: egui::accesskit::Action::Click,
                    data: None,
                },
            )],
        );
        assert!(!button(&frame(false, vec![])).1);
        assert!(p.graphics_test.active().is_none());
    }
    #[test]
    fn completed_and_partial_reports_stay_with_the_adapter_that_ran_them() {
        let mut tool = Tool::default();
        let mut gpu = resource("gpu-primary", Kind::Gpu);
        gpu.details
            .push(("Версия драйвера Windows".into(), "123.45".into()));
        let snapshot = sample(Instant::now(), vec![gpu.clone()]);
        for (key, end) in [
            ("gpu-primary", Ok(Some(6000.))),
            ("gpu-other", Err("Тест остановлен.".into())),
        ] {
            let (tx, rx) = mpsc::channel();
            gpu.key = key.into();
            tool.trials.insert(key.into(), Trial::new(&gpu, &snapshot));
            tool.job = Some(Job {
                key: key.into(),
                stop: Default::default(),
                rx,
            });
            tx.send(Message::Step(Update::Reading(Stage::Gpu, 90.)))
                .unwrap();
            if end.is_ok() {
                tx.send(Message::Step(Update::Reading(Stage::Combined, 60.)))
                    .unwrap();
            }
            tx.send(Message::End(end)).unwrap();
            tool.poll();
            assert!(tool.active().is_none());
        }
        let complete = tool.report("gpu-primary").unwrap();
        assert!(
            complete.contains("6000") && complete.contains("123.45") && complete.contains("60.00")
        );
        let partial = tool.report("gpu-other").unwrap();
        assert!(
            partial.contains("остановлен")
                && partial.contains("90.00")
                && !partial.contains("100 ×")
        );
        assert!(tool.report("gpu-missing").is_none());
    }
    #[test]
    fn a_stopped_soak_preserves_its_configuration_and_progress_without_a_score() {
        let gpu = resource("gpu", Kind::Gpu);
        let snapshot = sample(Instant::now(), vec![gpu.clone()]);
        let mut trial = Trial::new(&gpu, &snapshot);
        trial.soak = Some(soak::Record::new(stress::Config {
            seconds: 120,
            percent: 75,
            intensive: true,
            show_scene: true,
        }));
        let mut tool = Tool::default();
        tool.trials.insert(gpu.key.clone(), trial);
        let (tx, rx) = mpsc::channel();
        tool.job = Some(Job {
            key: gpu.key.clone(),
            stop: Default::default(),
            rx,
        });
        tx.send(Message::Soak(stress::Progress {
            target_bytes: 4 << 30,
            allocated_bytes: 4 << 30,
            checked_bytes: 6 << 30,
            frames: 384,
            presented_frames: 64,
            elapsed: Duration::from_secs(7),
        }))
        .unwrap();
        tx.send(Message::End(Err("Тест остановлен.".into())))
            .unwrap();
        tool.poll();
        let report = tool.report(&gpu.key).unwrap();
        assert!(report.contains(stress::NAME) && report.contains("120 с · 75 %"));
        assert!(report.contains("полных проходов: 1") && report.contains("384"));
        assert!(report.contains("передано на экран: 64"));
        assert!(report.contains("остановлен") && !report.contains("100 ×"));
        assert!(tool.active().is_none());
    }
}
