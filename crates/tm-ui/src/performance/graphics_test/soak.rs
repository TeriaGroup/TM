use eframe::egui::{self, Ui};
use std::{fmt::Write, time::Instant};
use tm_windows::performance::{
    Kind, Resource, Snapshot, Unit,
    scene_bench::soak::{Config, Progress},
};

pub(super) fn settings(ui: &mut Ui, config: &mut Config) {
    ui.weak("Сцена в 4K нагружает ЦП и GPU. Параллельно GPU записывает и сверяет данные во всём выделенном пуле видеопамяти.");
    ui.horizontal_wrapped(|ui| {
        ui.label("Время под нагрузкой");
        for (seconds, label) in [(30, "30 с"), (120, "2 мин"), (600, "10 мин")] {
            ui.selectable_value(&mut config.seconds, seconds, label);
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.label("Пул VRAM");
        for percent in [25, 50, 75] {
            ui.selectable_value(&mut config.percent, percent, format!("{percent} %"));
        }
    });
    ui.weak("Доля свободного локального бюджета после резерва 512 МиБ. Пул округляется вниз до блоков по 64 МиБ. Физическое размещение определяет Windows.");
    ui.horizontal_wrapped(|ui| {
        ui.label("Нагрузка");
        ui.selectable_value(&mut config.intensive, false, "Умеренная");
        ui.selectable_value(&mut config.intensive, true, "Интенсивная");
    });
    let pacing = if config.intensive {
        "Короткие паузы; дополнительные потоки ЦП считают симуляцию. Температура и время отклика могут вырасти."
    } else {
        "После каждого пакета тест отдыхает столько же, сколько работал. Размер пула VRAM от этого не меняется."
    };
    ui.weak(pacing);
    ui.checkbox(&mut config.show_scene, "Показывать сцену в отдельном окне");
    if config.show_scene {
        ui.weak("В окне вращается сетка текстурированных кубов. Разверните его, чтобы рассмотреть мерцание, полосы или искажения. Esc или закрытие окна остановит тест.");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::performance::regression::{resource, sample};
    use std::time::Duration;
    use tm_windows::performance::{Series, diagnostics::Sensor};
    #[test]
    fn peaks_only_use_live_samples_from_the_test_adapter_and_survive_a_missing_sensor() {
        let mut rec = Record::new(Config::default());
        let at = rec.started;
        let gpu = |key: &str, value: f64| {
            let mut gpu = resource(key, Kind::Gpu);
            gpu.diagnostics.sensors.push(Sensor {
                source: "test",
                series: Series {
                    key: "gpu-temp".into(),
                    label: "GPU".into(),
                    unit: Unit::Celsius,
                    value: Some(value),
                    limit: None,
                },
            });
            gpu
        };
        rec.observe(
            &sample(at - Duration::from_millis(1), vec![gpu("b", 95.)]),
            "b",
        );
        assert!(rec.last.is_none());
        rec.observe(&sample(at, vec![gpu("a", 99.), gpu("b", 64.)]), "b");
        rec.observe(
            &sample(
                at + Duration::from_secs(1),
                vec![gpu("a", 98.), gpu("b", 42.)],
            ),
            "b",
        );
        assert_eq!((rec.latest[4], rec.peak[4]), (Some(42.), Some(64.)));
        rec.observe(
            &sample(at + Duration::from_secs(2), vec![gpu("a", 96.)]),
            "b",
        );
        let mut report = String::new();
        rec.append_report(&mut report);
        assert_eq!(rec.latest[4], None);
        assert_eq!(rec.peak[4], Some(64.));
        assert_eq!(rec.peak[5], None);
        assert!(report.contains("64,0 °C") && !report.contains("96,0 °C"));
    }
}
const METRICS: [(&str, Unit); 7] = [
    ("Загрузка ЦП", Unit::Percent),
    ("Загрузка GPU", Unit::Percent),
    ("Выделенная память GPU (вся система)", Unit::Bytes),
    ("ЦП · пакет / кристалл", Unit::Celsius),
    ("GPU", Unit::Celsius),
    ("Hotspot GPU", Unit::Celsius),
    ("VRAM", Unit::Celsius),
];
pub(super) struct Record {
    pub config: Config,
    pub progress: Progress,
    started: Instant,
    last: Option<Instant>,
    latest: [Option<f64>; METRICS.len()],
    peak: [Option<f64>; METRICS.len()],
}
impl Record {
    pub fn new(config: Config) -> Self {
        Self {
            config,
            progress: Default::default(),
            started: Instant::now(),
            last: None,
            latest: Default::default(),
            peak: Default::default(),
        }
    }
    pub fn observe(&mut self, s: &Snapshot, key: &str) {
        if s.at < self.started || self.last.is_some_and(|last| last >= s.at) {
            return;
        }
        self.last = Some(s.at);
        let cpu = s.resources.iter().find(|r| r.kind == Kind::Cpu);
        let gpu = s
            .resources
            .iter()
            .find(|r| r.kind == Kind::Gpu && r.key == key);
        let series = |key: &str| gpu?.series.iter().find(|m| m.key == key)?.value;
        let sensor = |key: &str| gpu?.diagnostics.get(key)?.series.value;
        let cpu_temp = cpu
            .into_iter()
            .flat_map(|r: &Resource| r.diagnostics.sensors.iter())
            .filter(|m| {
                m.series.unit == Unit::Celsius
                    && m.series.key.starts_with("cpu-")
                    && (m.series.key.ends_with("-temp") || m.series.key.ends_with("-tdie"))
            })
            .filter_map(|m| m.series.value)
            .reduce(f64::max);
        self.latest = [
            s.cpu_percent.map(f64::from),
            series("busy"),
            series("vram"),
            cpu_temp,
            sensor("gpu-temp"),
            sensor("gpu-hotspot"),
            sensor("gpu-vram-temp"),
        ];
        for (peak, now) in self.peak.iter_mut().zip(self.latest) {
            if let Some(v) = now.filter(|v| v.is_finite()) {
                *peak = Some(peak.map_or(v, |p| p.max(v)));
            }
        }
    }
    fn lines(&self) -> [String; 4] {
        let p = self.progress;
        let bytes = |v: u64| Unit::Bytes.format(Some(v as f64));
        let mut frames = format!("Кадров 4K отрисовано: {}", p.frames);
        if self.config.show_scene {
            let _ = write!(frames, " · передано на экран: {}", p.presented_frames);
        }
        [
            self.config.label(),
            format!(
                "Пул VRAM: {} из {} · проверено уникальных данных: {}",
                bytes(p.allocated_bytes),
                bytes(p.target_bytes),
                bytes(p.checked_bytes.min(p.target_bytes))
            ),
            format!(
                "Под нагрузкой: {:.1} с · полных проходов: {} · сверено всего: {}",
                p.elapsed.as_secs_f64(),
                p.sweeps(),
                bytes(p.checked_bytes)
            ),
            frames,
        ]
    }
    pub fn append_report(&self, text: &mut String) {
        for line in self.lines() {
            let _ = writeln!(text, "{line}");
        }
        crate::export::tsv_line(text, ["Показатель", "Последнее", "Пик"]);
        for (i, (label, unit)) in METRICS.iter().enumerate() {
            crate::export::tsv_line(
                text,
                [
                    *label,
                    &unit.format(self.latest[i]),
                    &unit.format(self.peak[i]),
                ],
            );
        }
    }
    pub fn show(&self, ui: &mut Ui) {
        for line in self.lines() {
            ui.label(line);
        }
        egui::Grid::new("soak-sensors")
            .striped(true)
            .show(ui, |ui| {
                ui.strong("Показатель");
                ui.strong("Последнее");
                ui.strong("Пик");
                ui.end_row();
                for (i, (label, unit)) in METRICS.iter().enumerate() {
                    ui.label(*label);
                    ui.label(unit.format(self.latest[i]));
                    ui.label(unit.format(self.peak[i]));
                    ui.end_row();
                }
            });
        ui.weak("Пик — максимум полученных показаний за тест; «—» означает, что показаний нет.");
    }
}
