//! Bounded, explicitly started PC workloads. Preparation is outside the measurement interval.
mod disk;
mod host;

use super::{benchmark, scene_bench::LoadRenderer};
use std::{
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Profile {
    #[default]
    Integer,
    Dot,
    Matrix,
    Primes,
    RamAddress,
    RamInvert,
    RamCopy,
    Render,
    Pulse,
    GpuCopy,
    Combined,
    Sequential,
    Random,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Cpu,
    Memory,
    Gpu,
    Combined,
    Disk,
}

impl Profile {
    pub const ALL: [Self; 13] = [
        Self::Integer,
        Self::Dot,
        Self::Matrix,
        Self::Primes,
        Self::RamAddress,
        Self::RamInvert,
        Self::RamCopy,
        Self::Render,
        Self::Pulse,
        Self::GpuCopy,
        Self::Combined,
        Self::Sequential,
        Self::Random,
    ];
    pub fn target(self) -> Target {
        match self {
            Self::Integer | Self::Dot | Self::Matrix | Self::Primes => Target::Cpu,
            Self::RamAddress | Self::RamInvert | Self::RamCopy => Target::Memory,
            Self::Render | Self::Pulse | Self::GpuCopy => Target::Gpu,
            Self::Combined => Target::Combined,
            Self::Sequential | Self::Random => Target::Disk,
        }
    }
    pub fn uses_gpu(self) -> bool {
        matches!(self.target(), Target::Gpu | Target::Combined)
    }
    pub fn uses_workers(self) -> bool {
        matches!(
            self.target(),
            Target::Cpu | Target::Memory | Target::Combined
        )
    }
    pub fn info(self) -> (&'static str, &'static str) {
        let texts = match self {
            Self::Integer => (
                "ЦП · целые числа",
                "Цепочки сдвигов и XOR. После каждых 16 384 шагов результат сверяется с эталоном.",
            ),
            Self::Dot => (
                "ЦП · скалярное произведение",
                "Умножение и сложение в FP64. Каждая сумма сверяется с точным значением.",
            ),
            Self::Matrix => (
                "ЦП · матрицы FP64",
                "Перемножение матриц 16×16. Каждый элемент результата проверяется по независимой формуле.",
            ),
            Self::Primes => (
                "ЦП · простые числа",
                "Решето Эратосфена. Полный проход должен найти 3512 простых чисел ниже 32768.",
            ),
            Self::RamAddress => (
                "ОЗУ · адресный шаблон",
                "Каждый поток заполняет свой участок адресным шаблоном, затем считывает и сверяет его.",
            ),
            Self::RamInvert => (
                "ОЗУ · инверсии",
                "Прямой проход со сверкой и инверсией слов, затем обратный со сверкой инверсии.",
            ),
            Self::RamCopy => (
                "ОЗУ · блочное копирование",
                "Половина буфера отведена под источник, половина — под копию. Скорость учитывает только сверенные байты копии.",
            ),
            Self::Render => (
                "GPU · постоянная нагрузка 4K",
                "Непрерывный внеэкранный рендеринг D3D11. Учитываются завершённые кадры.",
            ),
            Self::Pulse => (
                "GPU · переменная нагрузка 4K",
                "Рендеринг и пауза чередуются каждые 500 мс. Средняя частота кадров включает паузы.",
            ),
            Self::GpuCopy => (
                "GPU · копирование текстур",
                "Две текстуры по 64 МиБ копируются в обе стороны на выбранном адаптере. Считаются полезные байты.",
            ),
            Self::Combined => (
                "ЦП + GPU · совместная нагрузка",
                "Потоки ЦП считают скалярные произведения одновременно с рендерингом 4K. Скорость ЦП и GPU измеряется отдельно.",
            ),
            Self::Sequential => (
                "Диск · последовательное чтение",
                "Чтение блоками 64 КиБ с проверкой данных, без файлового кэша Windows. Один запрос за раз.",
            ),
            Self::Random => (
                "Диск · случайное чтение 4 КиБ",
                "Псевдослучайный обход страниц по 4 КиБ со сверкой данных, без файлового кэша Windows. Один запрос за раз.",
            ),
        };
        (crate::i18n::tr(texts.0), crate::i18n::tr(texts.1))
    }
    pub fn rate(self, count: u64, elapsed: Duration) -> Option<String> {
        if elapsed.is_zero() || count == 0 {
            return None;
        }
        let (scale, unit) = match self {
            Self::Integer => (1e6, "млн шагов/с"),
            Self::Matrix | Self::Dot => (1e9, "Гфлопс"),
            Self::Primes => (1., "проходов/с"),
            Self::Render | Self::Pulse | Self::Combined => (1., "кадр/с"),
            Self::Random => (1., "IOPS"),
            _ => ((1 << 20) as f64, "МиБ/с"),
        };
        let unit = crate::i18n::tr(unit);
        Some(format!(
            "{:.2} {unit}",
            count as f64 / elapsed.as_secs_f64() / scale
        ))
    }
}

#[derive(Default, Clone, Copy, Debug)]
pub struct Reading {
    pub elapsed: Duration,
    pub count: u64,
    /// Checked CPU floating-point operations, only for the simultaneous CPU/GPU profile.
    pub cpu_work: u64,
}
fn running(stop: &AtomicBool) -> Result<(), String> {
    if stop.load(Ordering::Relaxed) {
        Err("Тест остановлен.".into())
    } else {
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub struct Config {
    pub seconds: u32,
    pub threads: usize,
    pub memory_mib: usize,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            seconds: 10,
            threads: benchmark::parallelism(),
            memory_mib: 64,
        }
    }
}
impl Config {
    pub const DURATIONS: [u32; 5] = [10, 30, 120, 600, 1800];
    pub const SIZES: [usize; 3] = [64, 256, 1024];
    fn ram_pairs(self, available: Option<u64>) -> Result<usize, String> {
        if !Self::SIZES.contains(&self.memory_mib) || !benchmark::fits(self.memory_mib, available) {
            return Err(format!(
                "Нельзя выделить {0} МиБ: выберите буфер не больше четверти доступной ОЗУ.",
                self.memory_mib
            ));
        }
        // Divide in pairs so source and destination in the copy test always have equal size.
        Ok((self.memory_mib << 20) / 16)
    }
}

pub fn run(
    profile: Profile,
    config: Config,
    gpu: Option<&str>,
    stop: &AtomicBool,
    mut notify: impl FnMut(Reading),
) -> Result<(), String> {
    running(stop)?;
    let threads = config.threads;
    if !Config::DURATIONS.contains(&config.seconds)
        || !(1..=benchmark::parallelism()).contains(&threads)
    {
        return Err("Недопустимая длительность или число потоков.".into());
    }
    let limit = Duration::from_secs(config.seconds.into());
    let mut workers = Vec::new();
    if profile.uses_workers() {
        let pairs = if profile.target() == Target::Memory {
            config.ram_pairs(benchmark::available_bytes())?
        } else {
            0
        };
        for i in 0..threads {
            running(stop)?;
            let words = 2 * (pairs / threads + usize::from(i < pairs % threads));
            workers.push(host::Host::new(profile, i, words)?);
        }
    }
    let renderer = if profile.uses_gpu() {
        Some(LoadRenderer::new(
            gpu.ok_or("Не выбран GPU.")?,
            profile == Profile::GpuCopy,
            stop,
        )?)
    } else {
        None
    };
    let mut disk = if profile.target() == Target::Disk {
        Some(disk::Disk::new(profile == Profile::Random, stop)?)
    } else {
        None
    };
    running(stop)?;
    let cpu = AtomicU64::new(0);
    let done = AtomicBool::new(false);
    let start = Instant::now();
    let deadline = start + limit;
    let mut next_update = start;
    let mut device_work = 0;
    thread::scope(|scope| {
        let mut handles = Vec::new();
        let mut outcome = Ok(());
        for mut worker in workers {
            let (cpu, done) = (&cpu, &done);
            let job = thread::Builder::new()
                .name("tm-stress-cpu".into())
                .spawn_scoped(scope, move || {
                    while !done.load(Ordering::Relaxed)
                        && !stop.load(Ordering::Relaxed)
                        && Instant::now() < deadline
                    {
                        match worker.batch() {
                            Ok(n) => {
                                cpu.fetch_add(n, Ordering::Relaxed);
                            }
                            Err(e) => {
                                done.store(true, Ordering::Relaxed);
                                return Err(e);
                            }
                        }
                    }
                    Ok(())
                });
            match job {
                Ok(handle) => handles.push(handle),
                Err(e) => {
                    outcome = Err(crate::i18n::fmt_tr(
                        "Не удалось запустить поток ЦП: {0}",
                        &[e.to_string()],
                    ));
                    break;
                }
            }
        }
        let reading = |device_work| {
            let host = cpu.load(Ordering::Relaxed);
            Reading {
                elapsed: start.elapsed(),
                count: if renderer.is_some() || profile.target() == Target::Disk {
                    device_work
                } else {
                    host
                },
                cpu_work: if profile == Profile::Combined {
                    host
                } else {
                    0
                },
            }
        };
        while outcome.is_ok()
            && !done.load(Ordering::Relaxed)
            && !stop.load(Ordering::Relaxed)
            && Instant::now() < deadline
        {
            if Instant::now() >= next_update {
                notify(reading(device_work));
                next_update = Instant::now() + Duration::from_millis(200);
            }
            let pause = profile == Profile::Pulse && start.elapsed().as_millis() % 1000 >= 500;
            let batch = if let Some(disk) = &mut disk {
                disk.batch()
            } else if let Some(renderer) = &renderer
                && !pause
            {
                renderer.batch(stop)
            } else {
                thread::sleep(Duration::from_millis(5));
                Ok(0)
            };
            match batch {
                Ok(n) => device_work += n,
                Err(e) => outcome = Err(e),
            }
        }
        done.store(true, Ordering::Relaxed);
        for h in handles {
            if let Err(e) = h
                .join()
                .unwrap_or_else(|_| Err("Рабочий поток ЦП прерван.".into()))
            {
                outcome = Err(e);
            }
        }
        let last = reading(device_work);
        notify(last);
        outcome?;
        running(stop)?;
        if last.count == 0 || (profile == Profile::Combined && last.cpu_work == 0) {
            return Err("За время теста не завершён ни один измеряемый блок нагрузки.".into());
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cpu_profiles_complete_checked_batches_and_cancel_with_partial_work() {
        for profile in [
            Profile::Integer,
            Profile::Dot,
            Profile::Matrix,
            Profile::Primes,
        ] {
            let stop = AtomicBool::new(false);
            let mut last = Reading::default();
            let outcome = run(
                profile,
                Config {
                    threads: 1,
                    ..Config::default()
                },
                None,
                &stop,
                |p| {
                    last = p;
                    if p.count > 0 {
                        stop.store(true, Ordering::Relaxed);
                    }
                },
            );
            assert!(outcome.unwrap_err().contains("остановлен"));
            assert!(profile.rate(last.count, last.elapsed).is_some());
        }
    }
    #[test]
    fn invalid_setup_never_emits_a_benchmark() {
        let stop = AtomicBool::new(false);
        for (p, seconds, threads) in [
            (Profile::Render, 10, 1),
            (Profile::Integer, 1, 1),
            (Profile::Dot, 30, 0),
        ] {
            assert!(
                run(
                    p,
                    Config {
                        seconds,
                        threads,
                        ..Config::default()
                    },
                    None,
                    &stop,
                    |_| panic!("unexpected measurement")
                )
                .is_err()
            );
        }
        stop.store(true, Ordering::Relaxed);
        assert!(
            run(
                Profile::Random,
                Config::default(),
                None,
                &stop,
                |_| panic!()
            )
            .unwrap_err()
            .contains("остановлен")
        );
    }
    #[test]
    fn every_buffer_preset_respects_the_live_quarter_memory_limit() {
        for memory_mib in Config::SIZES {
            let c = Config {
                memory_mib,
                ..Config::default()
            };
            let bytes = (memory_mib as u64) << 20;
            assert_eq!(c.ram_pairs(Some(4 * bytes)).unwrap() * 16, bytes as usize);
            assert!(c.ram_pairs(Some(4 * bytes - 1)).is_err());
            assert!(c.ram_pairs(None).is_err());
        }
        assert!(
            Config {
                memory_mib: usize::MAX,
                ..Config::default()
            }
            .ram_pairs(Some(u64::MAX))
            .is_err()
        );
    }
}
