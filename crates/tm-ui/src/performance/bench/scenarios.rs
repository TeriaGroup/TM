use super::*;
use sha2::{Digest, Sha256};
use tm_core::membench::{Config, ResultRow};
use tm_windows::i18n::{fmt_tr, tr};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(in crate::performance) enum Test {
    #[default]
    Standard,
    Scaling,
    Hash,
}
impl Test {
    pub fn title(self) -> &'static str {
        let text = match self {
            Self::Standard => "Память и кэш",
            Self::Scaling => "Масштабирование памяти",
            Self::Hash => "ЦП: SHA-256",
        };
        tr(text)
    }
}
fn lanes(limit: usize) -> impl Iterator<Item = usize> {
    [1, 2, 4, 8, 16, 32]
        .into_iter()
        .filter(move |n| *n <= limit)
}
enum Event {
    Phase(String),
    Memory(usize, ResultRow),
    Hash(f64),
    End(Result<(), String>),
}
struct Job {
    cancel: Arc<AtomicBool>,
    rx: Receiver<Event>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}
#[derive(Default)]
pub(super) struct Scenarios {
    pub test: Test,
    result_for: Option<(Test, usize)>,
    job: Option<Job>,
    phase: String,
    rows: Vec<(usize, ResultRow)>,
    hashes: Vec<f64>,
}
// One warmed 1 MiB block, streamed through a single SHA-256 context per pass.
fn hash_pass(block: &[u8], repeats: usize, stop: &AtomicBool) -> Result<f64, Failure> {
    let mut hash = Sha256::new();
    let at = Instant::now();
    for _ in 0..repeats {
        if stop.load(Ordering::Relaxed) {
            return Err(Failure::Cancelled);
        }
        hash.update(std::hint::black_box(block));
    }
    std::hint::black_box(hash.finalize());
    Ok((block.len() * repeats) as f64 / MIB as f64 / at.elapsed().as_secs_f64())
}
fn measure(
    test: Test,
    mib: usize,
    max_threads: usize,
    stop: &AtomicBool,
    mut send: impl FnMut(Event),
) -> Result<(), Failure> {
    match test {
        Test::Scaling => {
            for n in lanes(max_threads) {
                if stop.load(Ordering::Relaxed) {
                    return Err(Failure::Cancelled);
                }
                if !benchmark::fits(mib, benchmark::available_bytes()) {
                    return Err(Failure::Memory);
                }
                send(Event::Phase(fmt_tr(
                    "Потоков: {0} · буфер {1} МиБ",
                    &[n.to_string(), mib.to_string()],
                )));
                tm_core::membench::run_with_threads(
                    Config {
                        mode: Mode::Speed,
                        memory_bytes: mib * MIB,
                        line_bytes: 64,
                        caches: [None; 3],
                    },
                    n,
                    stop,
                    |e| {
                        if let Update::Measurement(r) = e {
                            send(Event::Memory(n, r));
                        }
                    },
                )?;
            }
        }
        Test::Hash => {
            let block = vec![0x5a; MIB];
            hash_pass(&block, 1, stop)?;
            for n in 1..=5 {
                send(Event::Phase(fmt_tr(
                    "SHA-256 · замер {0} из 5",
                    &[n.to_string()],
                )));
                send(Event::Hash(hash_pass(&block, 32, stop)?));
            }
        }
        Test::Standard => unreachable!("standard benchmark uses the existing trial runner"),
    }
    Ok(())
}
impl Scenarios {
    pub fn ongoing(&self) -> Option<&str> {
        self.job.as_ref().map(|_| self.phase.as_str())
    }
    pub fn has_report(&self) -> bool {
        self.result_for.is_some_and(|(t, _)| t == self.test)
    }
    fn start(&mut self, ctx: egui::Context, mib: usize) {
        if self.job.is_some() || self.test == Test::Standard {
            return;
        }
        let test = self.test;
        self.result_for = Some((test, mib));
        self.hashes.clear();
        self.rows.clear();
        self.phase = tr("Подготовка…").into();
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let token = cancel.clone();
        match std::thread::Builder::new()
            .name("performance-test".into())
            .spawn(move || {
                let outcome = measure(test, mib, benchmark::parallelism(), &token, |e| {
                    let _ = tx.send(e);
                    ctx.request_repaint();
                });
                let _ = tx.send(Event::End(outcome.map_err(|e| e.to_string())));
                ctx.request_repaint();
            }) {
            Ok(_) => self.job = Some(Job { cancel, rx }),
            Err(e) => self.phase = fmt_tr("Не удалось запустить тест: {0}", &[e.to_string()]),
        }
    }
    pub fn poll(&mut self) {
        let Some(j) = &self.job else {
            return;
        };
        loop {
            match j.rx.try_recv() {
                Ok(Event::Phase(p)) => self.phase = p,
                Ok(Event::Memory(n, r)) => self.rows.push((n, r)),
                Ok(Event::Hash(speed)) => self.hashes.push(speed),
                Ok(Event::End(r)) => {
                    self.phase = r.err().unwrap_or_else(|| tr("Тест завершён").into());
                    self.job = None;
                    break;
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.phase = tr("Поток измерения завершился без результата.").into();
                    self.job = None;
                    break;
                }
            }
        }
    }
    fn median(&self) -> Option<f64> {
        if self.hashes.len() != 5 {
            return None;
        }
        let mut sorted = self.hashes.clone();
        sorted.sort_by(f64::total_cmp);
        Some(sorted[2])
    }
    pub fn report(&self) -> String {
        let Some((test, mib)) = self.result_for.filter(|(t, _)| *t == self.test) else {
            return String::new();
        };
        let mut out = format!("{}\n{}\n", test.title(), self.phase);
        if test == Test::Scaling {
            out += &fmt_tr(
                "Общий буфер: {0} МиБ\nПотоки\tЧтение, ГиБ/с\tЗапись, ГиБ/с\tКопирование, ГиБ/с\tЗадержка, нс\n",
                &[mib.to_string()],
            );
            for (n, r) in &self.rows {
                out += &format!(
                    "{n}\t{:.2}\t{:.2}\t{:.2}\t{:.2}\n",
                    r.read, r.write, r.copy, r.latency
                );
            }
        } else {
            out += tr("1 поток · блок 1 МиБ · 32 МиБ за замер\nЗамер\tSHA-256, МиБ/с\n");
            for (i, v) in self.hashes.iter().enumerate() {
                out += &format!("{}\t{v:.2}\n", i + 1);
            }
            if let Some(v) = self.median() {
                out += &fmt_tr("Медиана\t{0}\n", &[format!("{v:.2}")]);
            }
        }
        out
    }
    pub fn show(&mut self, ui: &mut Ui, mib: &mut usize) {
        ui.heading(self.test.title());
        let idle = self.job.is_none();
        if self.test == Test::Scaling {
            let steps = lanes(benchmark::parallelism())
                .map(|n| n.to_string())
                .collect::<Vec<_>>()
                .join(", ");
            ui.label(fmt_tr("Потоки: {0}. На каждом шаге потоки делят один и тот же объём данных. Задержка — время зависимого обращения под нагрузкой.", &[steps]));
            ui.add_enabled_ui(idle, |ui| {
                egui::ComboBox::from_label(tr("Общий буфер"))
                    .selected_text(fmt_tr("{0} МиБ", &[mib.to_string()]))
                    .show_ui(ui, |ui| {
                        for n in SIZES {
                            ui.selectable_value(mib, n, fmt_tr("{0} МиБ", &[n.to_string()]));
                        }
                    });
            });
        } else {
            ui.label(tr("Один поток хеширует данные в памяти: 5 замеров по 32 МиБ после прогрева. Результат — медиана в МиБ/с."));
        }
        if let Some(job) = &self.job {
            if ui
                .add_enabled(
                    !job.cancel.load(Ordering::Relaxed),
                    egui::Button::new(tr("Остановить")),
                )
                .clicked()
            {
                job.cancel.store(true, Ordering::Relaxed);
            }
        } else if ui.button(tr("Запустить тест")).clicked() {
            self.start(ui.ctx().clone(), *mib);
        }
        if !self.has_report() {
            return;
        }
        ui.strong(&self.phase);
        if self.test == Test::Scaling && !self.rows.is_empty() {
            ui.label(fmt_tr(
                "Результаты · буфер {0} МиБ",
                &[self.result_for.unwrap().1.to_string()],
            ));
            let points: Vec<_> = self
                .rows
                .iter()
                .map(|(n, r)| (*n as f64, [Some(r.read), Some(r.write), Some(r.copy)]))
                .collect();
            let latency: Vec<_> = self
                .rows
                .iter()
                .map(|(n, r)| (*n as f64, [Some(r.latency)]))
                .collect();
            let domain = [1., points.last().unwrap().0.max(2.)];
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(ui.visuals().hyperlink_color, tr("Чтение"));
                ui.colored_label(ui.visuals().warn_fg_color, tr("Запись"));
                ui.strong(tr("Копирование"));
                ui.label(tr("ГиБ/с"));
            });
            super::super::sample_plot::show(ui, &points, domain, f64::INFINITY, None, |v| {
                fmt_tr("{0} ГиБ/с", &[number(v, 2)])
            });
            ui.label(tr("Задержка, нс"));
            super::super::sample_plot::show(ui, &latency, domain, f64::INFINITY, None, |v| {
                fmt_tr("{0} нс", &[number(v, 1)])
            });
            ui.weak(fmt_tr(
                "По горизонтали: от 1 до {0} потоков",
                &[self.rows.last().unwrap().0.to_string()],
            ));
            egui::ScrollArea::horizontal().show(ui, |ui| {
                egui::Grid::new("scaling-results")
                    .striped(true)
                    .show(ui, |ui| {
                        for v in ["Потоки", "Чтение", "Запись", "Копирование", "Задержка"]
                        {
                            ui.strong(v);
                        }
                        ui.end_row();
                        for (n, r) in &self.rows {
                            ui.label(n.to_string());
                            for v in [r.read, r.write, r.copy, r.latency] {
                                ui.label(number(v, 2));
                            }
                            ui.end_row();
                        }
                    })
            });
        }
        if self.test == Test::Hash {
            if let Some(v) = self.median() {
                ui.strong(fmt_tr("Медиана: {0} МиБ/с", &[number(v, 2)]));
            }
            for (i, v) in self.hashes.iter().enumerate() {
                ui.label(fmt_tr(
                    "Замер {0}: {1} МиБ/с",
                    &[(i + 1).to_string(), number(*v, 2)],
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scaling_measures_one_fixed_buffer_at_available_powers_of_two() {
        assert_eq!(lanes(6).collect::<Vec<_>>(), [1, 2, 4]);
        assert_eq!(lanes(64).collect::<Vec<_>>(), [1, 2, 4, 8, 16, 32]);
        let mut suite = Scenarios {
            test: Test::Scaling,
            result_for: Some((Test::Scaling, 1)),
            ..Default::default()
        };
        measure(
            Test::Scaling,
            1,
            benchmark::parallelism(),
            &AtomicBool::new(false),
            |event| {
                if let Event::Memory(n, r) = event {
                    assert_eq!(r.bytes, MIB);
                    assert!(
                        [r.read, r.write, r.copy, r.latency]
                            .iter()
                            .all(|v| v.is_finite() && *v > 0.)
                    );
                    suite.rows.push((n, r));
                }
            },
        )
        .unwrap();
        assert!(
            suite
                .rows
                .iter()
                .map(|(n, _)| *n)
                .eq(lanes(benchmark::parallelism()))
        );
        assert!(suite.report().contains("Общий буфер: 1 МиБ"));
    }
    #[test]
    fn cpu_hash_measures_five_passes_and_only_then_publishes_the_median() {
        let mut suite = Scenarios {
            test: Test::Hash,
            result_for: Some((Test::Hash, 0)),
            ..Default::default()
        };
        measure(Test::Hash, 0, 1, &AtomicBool::new(false), |event| {
            if let Event::Hash(speed) = event {
                assert!(suite.median().is_none());
                assert!(speed.is_finite() && speed > 0.);
                suite.hashes.push(speed);
            }
        })
        .unwrap();
        assert_eq!(suite.hashes.len(), 5);
        assert!(suite.hashes.contains(&suite.median().unwrap()));
        assert!(suite.report().contains("Медиана"));
    }
    #[test]
    fn cancelling_a_sweep_keeps_its_completed_row_and_stops_before_the_next_step() {
        let stop = AtomicBool::new(false);
        let mut done = Vec::new();
        let result = measure(Test::Scaling, 1, 2, &stop, |e| {
            if let Event::Memory(n, _) = e {
                done.push(n);
                stop.store(true, Ordering::Relaxed);
            }
        });
        assert!(matches!(result, Err(Failure::Cancelled)));
        assert_eq!(done, [1]);
        assert!(matches!(
            measure(Test::Hash, 1, 1, &stop, |_| panic!("unexpected reading")),
            Err(Failure::Cancelled)
        ));
    }
}
