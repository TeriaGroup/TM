//! Sustained, unscored 4K rendering and GPU memory pattern verification.
mod display;
mod memory;
mod window;

use super::{Renderer, Scene, running};
use memory::Pool;
use std::{
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

pub const NAME: &str = "Нагрузка и VRAM · D3D11 · 3840×2160";
const BLOCK_BYTES: u64 = 64 << 20;
const RESERVE: u64 = 512 << 20;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Config {
    pub seconds: u32,
    pub percent: u32,
    pub intensive: bool,
    pub show_scene: bool,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            seconds: 30,
            percent: 50,
            intensive: false,
            show_scene: true,
        }
    }
}
impl Config {
    pub fn label(self) -> String {
        let pace = if self.intensive {
            crate::i18n::tr("интенсивная")
        } else {
            crate::i18n::tr("умеренная")
        };
        let display = if self.show_scene {
            crate::i18n::tr("с окном сцены")
        } else {
            crate::i18n::tr("без окна сцены")
        };
        crate::i18n::fmt_tr(
            "{0} с · {1} % свободного бюджета после резерва · {2} нагрузка · {3}",
            &[
                self.seconds.to_string(),
                self.percent.to_string(),
                pace.to_string(),
                display.to_string(),
            ],
        )
    }
}
#[derive(Default, Clone, Copy, Debug)]
pub struct Progress {
    pub target_bytes: u64,
    pub allocated_bytes: u64,
    /// Cumulative bytes successfully compared, including repeated sweeps.
    pub checked_bytes: u64,
    pub frames: u64,
    /// Under-load frames accepted by DXGI for presentation (not the monitor's refresh count).
    pub presented_frames: u64,
    pub elapsed: Duration,
}
impl Progress {
    pub fn sweeps(self) -> u64 {
        self.checked_bytes
            .checked_div(self.target_bytes)
            .unwrap_or(0)
    }
}

fn free_budget(budget: u64, used: u64, dedicated: u64) -> u64 {
    budget.min(dedicated).saturating_sub(used)
}
fn block_count(free: u64, percent: u32) -> Result<usize, String> {
    let blocks = u128::from(free.saturating_sub(RESERVE)) * u128::from(percent)
        / 100
        / u128::from(BLOCK_BYTES);
    if blocks == 0 {
        return Err("Недостаточно выделенной видеопамяти для проверки с резервом 512 МиБ.".into());
    }
    usize::try_from(blocks).map_err(|_| "Слишком большой пул видеопамяти.".into())
}
fn rest(active: Duration, intensive: bool, stop: &AtomicBool) -> Result<(), String> {
    let delay = if intensive { active / 8 } else { active };
    let until = Instant::now() + delay;
    loop {
        running(stop)?;
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(());
        }
        thread::sleep(left.min(Duration::from_millis(20)));
    }
}

pub fn run(
    key: &str,
    config: Config,
    stop: &AtomicBool,
    send: impl FnMut(Progress),
) -> Result<(), String> {
    running(stop)?;
    if !matches!(config.seconds, 30 | 120 | 600) || !matches!(config.percent, 25 | 50 | 75) {
        return Err("Недопустимые параметры нагрузки.".into());
    }
    let (renderer, desc) = Renderer::new(key, [3840, 2160], stop)?;
    renderer.check_frame(stop)?;
    let dedicated = desc.DedicatedVideoMemory as u64;
    if config.show_scene {
        window::with_window(stop, |window| {
            let mut display = display::Display::new(&renderer, window).map_err(|e| {
                crate::i18n::fmt_tr("Подготовка вывода сцены: {0}", &[e.to_string()])
            })?;
            window.show();
            display.present(&renderer)?;
            exercise(&renderer, dedicated, config, stop, Some(display), send)
        })
    } else {
        exercise(&renderer, dedicated, config, stop, None, send)
    }
}
fn exercise(
    renderer: &Renderer,
    dedicated: u64,
    config: Config,
    stop: &AtomicBool,
    mut display: Option<display::Display<'_>>,
    mut send: impl FnMut(Progress),
) -> Result<(), String> {
    let available = || {
        let b = renderer.budget()?;
        Ok::<_, String>(free_budget(b.Budget, b.CurrentUsage, dedicated))
    };
    let count = block_count(available()?, config.percent)?;
    let mut pool = Pool::new(renderer)?;
    let mut p = Progress {
        target_bytes: count as u64 * BLOCK_BYTES,
        ..Default::default()
    };
    send(p);
    for _ in 0..count {
        running(stop)?;
        if available()? < RESERVE + BLOCK_BYTES {
            return Err("Локальный бюджет VRAM уменьшился при выделении памяти.".into());
        }
        let batch = Instant::now();
        pool.allocate(renderer, stop)?;
        p.allocated_bytes += BLOCK_BYTES;
        send(p);
        rest(batch.elapsed(), config.intensive, stop)?;
    }

    // Helpers own independent simulations; the D3D immediate context stays on this thread.
    let done = AtomicBool::new(false);
    struct Finish<'a>(&'a AtomicBool);
    impl Drop for Finish<'_> {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Relaxed);
        }
    }
    thread::scope(|scope| {
        let _finish = Finish(&done);
        if config.intensive {
            let workers = thread::available_parallelism().map_or(1, usize::from);
            for _ in 0..(workers / 2).saturating_sub(1).min(7) {
                thread::Builder::new()
                    .name("tm-soak-cpu".into())
                    .spawn_scoped(scope, || {
                        let mut scene = Scene::new();
                        while !done.load(Ordering::Relaxed) && !stop.load(Ordering::Relaxed) {
                            scene.tick();
                            std::hint::black_box(&scene.poses);
                        }
                    })
                    .map_err(|e| crate::i18n::fmt_tr("Запуск расчёта ЦП: {0}", &[e.to_string()]))?;
            }
        }
        let mut scene = Scene::new();
        let start = Instant::now();
        let limit = Duration::from_secs(u64::from(config.seconds));
        let mut report_at = start;
        let mut index = 0;
        let result = (|| {
            while start.elapsed() < limit {
                running(stop)?;
                let batch = Instant::now();
                if batch >= report_at {
                    if available()? < RESERVE {
                        return Err(
                            "Бюджет VRAM уменьшился: тест остановлен для сохранения резерва."
                                .into(),
                        );
                    }
                    p.elapsed = start.elapsed();
                    send(p);
                    report_at = batch + Duration::from_millis(250);
                }
                for _ in 0..4 {
                    scene.tick();
                    renderer.upload(&scene);
                    renderer.draw();
                }
                pool.exercise(&renderer.ctx, index, p.sweeps() as u32, false, stop)?;
                p.frames += 4;
                p.checked_bytes += BLOCK_BYTES;
                if let Some(display) = &mut display {
                    p.presented_frames += u64::from(display.present(renderer)?);
                }
                index = (index + 1) % count;
                rest(batch.elapsed(), config.intensive, stop)?;
            }
            running(stop)?;
            if p.sweeps() == 0 {
                return Err("Время истекло до полной проверки пула VRAM.".into());
            }
            Ok(())
        })();
        p.elapsed = start.elapsed();
        send(p);
        result
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pool_fits_both_limits_with_headroom_and_only_counts_full_sweeps() {
        let gib = 1 << 30;
        assert_eq!(free_budget(10 * gib, gib, 8 * gib), 7 * gib);
        assert_eq!(free_budget(gib, 2 * gib, 8 * gib), 0);
        assert!(block_count(RESERVE, 75).is_err());
        let blocks = block_count(8 * gib + RESERVE, 75).unwrap();
        assert_eq!(blocks, 96);
        let mut p = Progress {
            target_bytes: blocks as u64 * BLOCK_BYTES,
            ..Default::default()
        };
        p.checked_bytes = p.target_bytes - 1;
        assert_eq!(p.sweeps(), 0);
        p.checked_bytes += 1;
        assert_eq!(p.sweeps(), 1);
    }
}
