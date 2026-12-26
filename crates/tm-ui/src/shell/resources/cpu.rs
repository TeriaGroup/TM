use super::gpu_pct;
use eframe::egui::{self, Ui};
use std::{
    fmt::Write,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::{Duration, Instant},
};
use tm_core::ProcessKey;
use tm_windows::details::cpu_load::{self, Measurement};
use tm_windows::i18n::tr;

type Sample = Result<Measurement, String>;
struct Pending {
    keys: Vec<ProcessKey>,
    receiver: Receiver<Sample>,
    worker: thread::JoinHandle<()>,
}
#[derive(Default)]
pub(in crate::shell) struct CpuView {
    pub(super) open: bool,
    software: bool,
    keys: Vec<ProcessKey>,
    pending: Option<Pending>,
    result: Option<(Instant, Sample)>,
}
fn percent(load: Option<f64>) -> String {
    load.map(gpu_pct).unwrap_or_else(|| "—".into())
}
impl CpuView {
    pub(super) fn reset(&mut self) {
        self.open = false;
        self.keys.clear();
        self.result = None;
        if let Some(job) = &mut self.pending {
            job.keys.clear();
        }
    }
    pub(super) fn select(&mut self, keys: &[ProcessKey]) {
        if self.keys != keys {
            self.keys = keys.to_vec();
            self.result = None;
            if let Some(job) = &mut self.pending {
                job.keys.clear();
            }
        }
    }
    fn update(&mut self, ctx: &egui::Context) {
        if let Some(job) = &self.pending {
            let result = match job.receiver.try_recv() {
                Ok(r) => r,
                Err(TryRecvError::Disconnected) => Err("Сбор показателей ЦП прерван.".into()),
                Err(TryRecvError::Empty) => return,
            };
            if job.keys == self.keys {
                self.result = Some((Instant::now(), result));
            }
            self.pending = None;
        }
        let delay = Duration::from_secs(1);
        if let Some((at, _)) = &self.result
            && at.elapsed() < delay
        {
            ctx.request_repaint_after(delay.saturating_sub(at.elapsed()));
            return;
        }
        let (tx, rx) = mpsc::channel();
        let keys = self.keys.clone();
        let repaint = ctx.clone();
        match thread::Builder::new()
            .name("app-cpu-load".into())
            .spawn(move || {
                let _ = tx.send(cpu_load::measure(&keys));
                repaint.request_repaint();
            }) {
            Ok(worker) => {
                self.pending = Some(Pending {
                    keys: self.keys.clone(),
                    receiver: rx,
                    worker,
                })
            }
            Err(e) => self.result = Some((Instant::now(), Err(e.to_string()))),
        }
    }
    pub(super) fn show(&mut self, ui: &mut Ui, height: f32) {
        self.update(ui.ctx());
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.software, false, tr("Логические ЦП"));
            ui.selectable_value(&mut self.software, true, tr("Потоки приложения"));
        });
        let Some((_, result)) = &self.result else {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(tr("Измеряем загрузку потоков…"));
            });
            return;
        };
        let sample = match result {
            Ok(s) => s,
            Err(e) => {
                ui.label(e);
                return;
            }
        };
        let interval = format!("{:.1}", sample.seconds).replace('.', ",");
        ui.weak(format!(
            "За {interval} с · 100 % — полная загрузка одного логического ЦП."
        ));
        let scroll = egui::ScrollArea::vertical()
            .max_height((height - 85.).max(56.))
            .id_salt(("cpu-load", self.software));
        let row_height = ui.spacing().interact_size.y;
        if !self.software {
            match &sample.processors {
                Ok(cpus) => {
                    ui.weak(tr("Доля времени каждого ЦП, которую заняло приложение. Прочерк — нет полного замера."));
                    scroll.show_rows(ui, row_height, cpus.len(), |ui, range| {
                        for i in range {
                            load_row(ui, format!("ЦП {i}"), cpus[i], row_height);
                        }
                    });
                    return;
                }
                Err(e) => {
                    ui.label(e);
                    ui.strong(tr("Потоки приложения"));
                }
            }
        }
        ui.weak(tr(
            "Загрузка потоков, работавших или ожидавших в конце замера, по убыванию.",
        ));
        scroll.show_rows(ui, row_height, sample.threads.len(), |ui, range| {
            for t in &sample.threads[range] {
                load_row(
                    ui,
                    format!("TID {} · PID {}", t.tid, t.pid),
                    t.percent,
                    row_height,
                );
            }
        });
    }
    pub(super) fn append_report(&self, text: &mut String) {
        if !self.open {
            return;
        }
        let Some((_, result)) = &self.result else {
            return;
        };
        let _ = write!(text, "\r\nПотоки ЦП · 100 % = один логический ЦП");
        match result {
            Err(e) => {
                let _ = write!(text, "\r\n{e}");
            }
            Ok(sample) => {
                let seconds = format!("{:.1}", sample.seconds).replace('.', ",");
                let _ = write!(text, "\r\nИнтервал: {seconds} с");
                match &sample.processors {
                    Ok(cpus) => {
                        for (i, &p) in cpus.iter().enumerate() {
                            let _ = write!(text, "\r\nЦП {i}\t{}", percent(p));
                        }
                    }
                    Err(e) => {
                        let _ = write!(text, "\r\n{e}");
                    }
                }
                for t in &sample.threads {
                    let _ = write!(
                        text,
                        "\r\nTID {} · PID {}\t{}",
                        t.tid,
                        t.pid,
                        percent(t.percent)
                    );
                }
            }
        }
    }
}
impl Drop for CpuView {
    fn drop(&mut self) {
        // Finish and stop our kernel session before the application exits.
        if let Some(job) = self.pending.take() {
            let _ = job.worker.join();
        }
    }
}
fn load_row(ui: &mut Ui, label: String, load: Option<f64>, height: f32) {
    ui.horizontal(|ui| {
        let value = percent(load);
        let width = ui.available_width();
        ui.add_sized(
            [(width * 0.50).min(220.), height],
            egui::Label::new(label).truncate(),
        );
        if let Some(pct) = load
            && width > 250.
        {
            ui.add(
                egui::ProgressBar::new((pct / 100.) as f32).desired_width((width * 0.25).min(130.)),
            );
        }
        ui.label(value);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use tm_windows::details::cpu_load::ThreadLoad;
    #[test]
    fn copy_uses_only_the_measurement_for_the_displayed_process_instances() {
        let key = ProcessKey {
            pid: 7,
            created_at: Some(1),
        };
        let mut view = CpuView::default();
        view.select(&[key]);
        view.open = true;
        view.result = Some((
            Instant::now(),
            Ok(Measurement {
                seconds: 1.,
                processors: Ok(vec![Some(0.), None, Some(12.5)]),
                threads: vec![ThreadLoad {
                    pid: 7,
                    tid: 11,
                    percent: Some(12.5),
                }],
            }),
        ));
        let mut text = String::new();
        view.append_report(&mut text);
        assert!(
            text.contains("ЦП 1\t—")
                && text.contains("ЦП 2\t12,5 %")
                && text.contains("TID 11 · PID 7\t12,5 %")
        );
        view.select(&[ProcessKey {
            created_at: Some(2),
            ..key
        }]);
        text.clear();
        view.append_report(&mut text);
        assert!(text.is_empty());
    }
}
