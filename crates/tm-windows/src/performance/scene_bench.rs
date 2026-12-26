//! Versioned offscreen 3D benchmark. Only runs on explicit request.
mod renderer;
pub mod soak;
use renderer::Renderer;
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

pub const PRESET: &str = "TM 3D v1 · D3D11 · 1920×1080 · 4096 объектов";
const SIDE: usize = 64;
const COUNT: usize = SIDE * SIDE;
const BATCH: u32 = 8;
const SAMPLE: Duration = Duration::from_secs(2);
const TEXTURE_SIDE: u32 = 4096;
const TEXTURE_BYTES: u64 = TEXTURE_SIDE as u64 * TEXTURE_SIDE as u64 * 4;

struct Scene {
    poses: Vec<[f32; 4]>,
    speed: Vec<f32>,
    step: u32,
}
impl Scene {
    fn new() -> Self {
        let poses = (0..COUNT)
            .map(|i| {
                let x = (i % SIDE) as f32 - 31.5;
                let y = (i / SIDE) as f32 - 31.5;
                [
                    x * 0.06,
                    y * 0.034,
                    2.25 + 0.18 * (x * 0.2 + y * 0.3).sin(),
                    (x + y) * 0.17,
                ]
            })
            .collect();
        Self {
            poses,
            speed: vec![0.; COUNT],
            step: 0,
        }
    }
    fn tick(&mut self) {
        for _ in 0..4 {
            // Four neighbours on a toroidal lattice. All velocities see the same positions.
            for (i, v) in self.speed.iter_mut().enumerate() {
                let row = i & !(SIDE - 1);
                let z = self.poses[i][2];
                let sum = self.poses[row | ((i + 1) % SIDE)][2]
                    + self.poses[row | ((i + SIDE - 1) % SIDE)][2]
                    + self.poses[(i + SIDE) % COUNT][2]
                    + self.poses[(i + COUNT - SIDE) % COUNT][2];
                *v = 0.993 * *v + 0.045 * (sum - 4. * z) + 0.006 * (2.25 - z);
            }
            self.speed[self.step as usize % COUNT] += 0.06;
            for (p, v) in self.poses.iter_mut().zip(&self.speed) {
                p[2] += v;
                p[3] = (p[3] + 0.008 + v) % std::f32::consts::TAU;
            }
            self.step = self.step.wrapping_add(17);
        }
    }
}
fn running(stop: &AtomicBool) -> Result<(), String> {
    if stop.load(Ordering::Relaxed) {
        Err("Тест остановлен.".into())
    } else {
        Ok(())
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Stage {
    Cpu,
    Gpu,
    Copy,
    Combined,
}
impl Stage {
    pub fn label(self) -> &'static str {
        let text = match self {
            Self::Cpu => "ЦП · обновление сцены",
            Self::Gpu => "GPU · рендеринг",
            Self::Copy => "Память GPU · копирование",
            Self::Combined => "ЦП + GPU · полный кадр",
        };
        crate::i18n::tr(text)
    }
    pub fn unit(self) -> &'static str {
        let text = match self {
            Self::Cpu => "обновлений/с",
            Self::Copy => "ГиБ/с",
            _ => "кадр/с",
        };
        crate::i18n::tr(text)
    }
}
pub enum Update {
    Adapter {
        name: String,
        dedicated: u64,
        shared: u64,
    },
    Phase(Stage),
    Reading(Stage, f64),
}

/// A completed 4K render or texture-copy batch for the timed PC workloads.
pub(super) struct LoadRenderer {
    renderer: Renderer,
    copy: bool,
}
impl LoadRenderer {
    pub fn new(key: &str, copy: bool, stop: &AtomicBool) -> Result<Self, String> {
        let (renderer, _) = Renderer::new(key, [3840, 2160], stop)?;
        renderer.check_frame(stop)?;
        renderer.bind_material(!copy);
        Ok(Self { renderer, copy })
    }
    pub fn batch(&self, stop: &AtomicBool) -> Result<u64, String> {
        self.renderer.start_timing();
        for i in 0..4 {
            running(stop)?;
            if self.copy {
                self.renderer.copy(i);
            } else {
                self.renderer.draw();
            }
        }
        // The suite uses wall time; waiting for the query prevents counting queued work.
        self.renderer.finish_timing(stop)?;
        Ok(if self.copy { 4 * TEXTURE_BYTES } else { 4 })
    }
}
fn timed_batch(
    stage: Stage,
    renderer: &Renderer,
    scene: &mut Scene,
    stop: &AtomicBool,
) -> Result<Option<f64>, String> {
    if matches!(stage, Stage::Cpu) {
        let at = Instant::now();
        for _ in 0..BATCH {
            scene.tick();
            std::hint::black_box(&scene.poses);
        }
        return Ok(Some(at.elapsed().as_secs_f64()));
    }
    let at = Instant::now();
    renderer.start_timing();
    for i in 0..BATCH {
        running(stop)?;
        match stage {
            Stage::Copy => renderer.copy(i),
            Stage::Combined => {
                scene.tick();
                renderer.upload(scene);
                renderer.draw();
            }
            Stage::Gpu => renderer.draw(),
            Stage::Cpu => unreachable!(),
        }
    }
    let gpu = renderer.finish_timing(stop)?;
    Ok(if matches!(stage, Stage::Combined) {
        Some(at.elapsed().as_secs_f64())
    } else {
        gpu
    })
}
pub fn run(key: &str, stop: &AtomicBool, mut send: impl FnMut(Update)) -> Result<f64, String> {
    running(stop)?;
    let (renderer, desc) = Renderer::new(key, [1920, 1080], stop)?;
    send(Update::Adapter {
        name: super::wide_text(&desc.Description),
        dedicated: desc.DedicatedVideoMemory as u64,
        shared: desc.SharedSystemMemory as u64,
    });
    renderer.check_frame(stop)?;
    let mut combined = 0.;
    for stage in [Stage::Cpu, Stage::Gpu, Stage::Copy, Stage::Combined] {
        running(stop)?;
        send(Update::Phase(stage));
        let mut scene = Scene::new();
        renderer.upload(&scene);
        renderer.bind_material(!matches!(stage, Stage::Copy));
        let warm = Instant::now();
        while warm.elapsed() < Duration::from_millis(300) {
            running(stop)?;
            timed_batch(stage, &renderer, &mut scene, stop)?;
        }
        let at = Instant::now();
        let (mut batches, mut seconds, mut invalid) = (0u32, 0., 0);
        while batches < 3 || at.elapsed() < SAMPLE {
            running(stop)?;
            if let Some(elapsed) = timed_batch(stage, &renderer, &mut scene, stop)? {
                batches += 1;
                seconds += elapsed;
            } else {
                invalid += 1;
                if invalid >= 8 {
                    return Err("GPU не вернул устойчивых временных отметок.".into());
                }
            }
        }
        let rate = f64::from(batches) * f64::from(BATCH) / seconds;
        let rate = if matches!(stage, Stage::Copy) {
            rate * TEXTURE_BYTES as f64 / (1u64 << 30) as f64
        } else {
            rate
        };
        if !rate.is_finite() || rate <= 0. {
            return Err("Недействительное время замера.".into());
        }
        send(Update::Reading(stage, rate));
        if matches!(stage, Stage::Combined) {
            combined = rate;
        }
    }
    running(stop)?;
    Ok(100. * combined)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cpu_and_combined_get_the_same_repeatable_moving_scene() {
        let mut a = Scene::new();
        let mut b = Scene::new();
        let before = a.poses.clone();
        for _ in 0..40 {
            a.tick();
            b.tick();
        }
        assert_eq!(a.poses, b.poses);
        assert_ne!(a.poses, before);
        assert!(a.poses.iter().flatten().all(|v| v.is_finite()));
    }
    #[test]
    fn missing_or_cancelled_hardware_never_falls_back_or_reports_a_score() {
        let cancel = AtomicBool::new(true);
        assert!(
            run("gpu-missing", &cancel, |_| panic!("unexpected GPU"))
                .unwrap_err()
                .contains("остановлен")
        );
        cancel.store(false, Ordering::Relaxed);
        assert!(
            run("gpu-missing", &cancel, |_| panic!(
                "unexpected fallback adapter"
            ))
            .is_err()
        );
    }
}
