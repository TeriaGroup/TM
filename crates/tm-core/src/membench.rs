//! In-process memory/cache measurement. No work occurs until explicitly started.
mod parallel;
use std::{
    hint::black_box,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Speed,
    Quick,
    Extended,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Read,
    Write,
    Copy,
    Latency,
}
impl Operation {
    pub const ALL: [Self; 4] = [Self::Read, Self::Write, Self::Copy, Self::Latency];
    pub fn label(self) -> &'static str {
        match self {
            Self::Read => "Чтение",
            Self::Write => "Запись",
            Self::Copy => "Копирование",
            Self::Latency => "Задержка",
        }
    }
}
#[derive(Clone, Debug)]
pub struct ResultRow {
    pub level: &'static str,
    pub bytes: usize,
    pub read: f64,
    pub write: f64,
    pub copy: f64,
    pub latency: f64,
}
#[derive(Clone, Debug)]
pub enum Update {
    Progress {
        phase: String,
        completed: usize,
        total: usize,
    },
    Reading {
        level: &'static str,
        bytes: usize,
        operation: Operation,
        value: f64,
    },
    Measurement(ResultRow),
}
#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    Cancelled,
    Memory,
    Worker,
    Corrupt {
        offset: usize,
        expected: u64,
        actual: u64,
    },
}
impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cancelled => write!(f, "Тест остановлен"),
            Self::Worker => write!(f, "Не удалось запустить или завершить рабочий поток теста"),
            Self::Memory => write!(
                f,
                "Не удалось выделить запрошенный буфер из доступной памяти"
            ),
            Self::Corrupt {
                offset,
                expected,
                actual,
            } => write!(
                f,
                "Несовпадение по смещению 0x{offset:X}: ожидалось {expected:016X}, прочитано {actual:016X}"
            ),
        }
    }
}
pub struct Config {
    pub mode: Mode,
    pub memory_bytes: usize,
    pub caches: [Option<usize>; 3],
    pub line_bytes: usize,
}
const CHUNK: usize = 8192;
fn running(stop: &AtomicBool) -> Result<(), Failure> {
    if stop.load(Ordering::Relaxed) {
        Err(Failure::Cancelled)
    } else {
        Ok(())
    }
}
fn mix(mut v: u64) -> u64 {
    v ^= v >> 30;
    v = v.wrapping_mul(0xbf58476d1ce4e5b9);
    v ^= v >> 27;
    v.wrapping_mul(0x94d049bb133111eb) ^ (v >> 31)
}
fn pattern(pass: usize, i: usize) -> u64 {
    match pass {
        0 => i as u64 ^ 0x9e3779b97f4a7c15,
        1 => {
            if i.is_multiple_of(2) {
                0x5555555555555555
            } else {
                0xaaaaaaaaaaaaaaaa
            }
        }
        2 => mix(i as u64),
        3 => !pattern(0, i),
        4 => !pattern(1, i),
        5 => !mix(i as u64),
        6 => 1u64.rotate_left(i as u32),
        _ => !1u64.rotate_left(i as u32),
    }
}
fn check(x: u64, want: u64, i: usize) -> Result<(), Failure> {
    if x == want {
        Ok(())
    } else {
        Err(Failure::Corrupt {
            offset: i * 8,
            expected: want,
            actual: x,
        })
    }
}
fn verify(data: &[u64], pass: usize, stop: &AtomicBool) -> Result<(), Failure> {
    for (c, buf) in black_box(data).chunks(CHUNK).enumerate() {
        running(stop)?;
        for (j, &x) in buf.iter().enumerate() {
            let i = c * CHUNK + j;
            check(x, pattern(pass, i), i)?;
        }
    }
    Ok(())
}
fn march(data: &mut [u64], stop: &AtomicBool) -> Result<(), Failure> {
    for c in data.chunks_mut(CHUNK) {
        running(stop)?;
        c.fill(0);
    }
    // March C-: ⇕(w0) ↑(r0,w1) ↑(r1,w0) ↓(r0,w1) ↓(r1,w0) ⇕(r0).
    for (reverse, expected) in [
        (false, 0u64),
        (false, u64::MAX),
        (true, 0),
        (true, u64::MAX),
    ] {
        let len = data.len();
        for block in (0..len).step_by(CHUNK) {
            running(stop)?;
            for j in block..(block + CHUNK).min(len) {
                let i = if reverse { len - 1 - j } else { j };
                let x = &mut data[i];
                check(black_box(*x), expected, i)?;
                *x = !expected;
            }
        }
        black_box(&*data);
    }
    for (c, buf) in black_box(data).chunks(CHUNK).enumerate() {
        running(stop)?;
        for (j, &v) in buf.iter().enumerate() {
            check(v, 0, c * CHUNK + j)?
        }
    }
    Ok(())
}
fn cycle(data: &mut [u64], stride: usize, stop: &AtomicBool) -> Result<usize, Failure> {
    let n = data.len() / stride;
    for i in 0..n {
        if i % CHUNK == 0 {
            running(stop)?
        }
        data[i * stride] = i as u64;
    }
    let mut seed = 0xab1ad5c011ec7ed3u64;
    // Sattolo: one cycle visiting every cache line, rather than many short cycles.
    for i in (1..n).rev() {
        if i % CHUNK == 0 {
            running(stop)?
        }
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        data.swap(i * stride, (seed % (i as u64)) as usize * stride);
    }
    Ok(n)
}
fn measured(
    stop: &AtomicBool,
    repeats: usize,
    minimum: Duration,
    mut pass: impl FnMut() -> Result<usize, Failure>,
) -> Result<f64, Failure> {
    pass()?; // warm the code, pages and, for the small working sets, the cache
    let mut rates = [0.; 5];
    for sample in &mut rates[..repeats] {
        let start = Instant::now();
        let mut count = 0u64;
        loop {
            running(stop)?;
            count += pass()? as u64;
            if start.elapsed() >= minimum {
                break;
            }
        }
        *sample = count as f64 / start.elapsed().as_secs_f64();
    }
    rates[..repeats].sort_by(f64::total_cmp);
    Ok(rates[repeats / 2])
}
/// Bandwidth counts useful bytes (copy counts its payload once). Latency is ns / dependent access.
pub fn run(cfg: Config, stop: &AtomicBool, notify: impl FnMut(Update)) -> Result<(), Failure> {
    run_with_threads(cfg, 1, stop, notify)
}
pub fn run_with_threads(
    cfg: Config,
    threads: usize,
    stop: &AtomicBool,
    mut notify: impl FnMut(Update),
) -> Result<(), Failure> {
    running(stop)?;
    if !(4096..=1024 * 1024 * 1024).contains(&cfg.memory_bytes) || !(1..=64).contains(&threads) {
        return Err(Failure::Memory);
    }
    let words = cfg.memory_bytes / 8;
    let mut data = Vec::new();
    data.try_reserve_exact(words).map_err(|_| Failure::Memory)?;
    let mut levels = Vec::new();
    let stride = cfg.line_bytes.clamp(16, 256).next_power_of_two() / 8;
    for (label, n) in ["L1D", "L2", "L3"].into_iter().zip(cfg.caches) {
        if let Some(n) = n.filter(|n| *n >= 4096 && *n < cfg.memory_bytes) {
            levels.push((label, (n / 4 * 3 / 8 / stride) * stride));
        }
    }
    levels.retain(|(_, n)| *n >= stride * threads);
    if words < stride * threads {
        return Err(Failure::Memory);
    }
    let label = match cfg.caches.into_iter().flatten().filter(|n| *n > 0).max() {
        Some(llc) if threads == 1 && cfg.memory_bytes > llc => "ОЗУ",
        _ => "Буфер",
    };
    // Show the selected buffer first; cache measurements are the reference levels.
    levels.insert(0, (label, words));
    let full = cfg.mode == Mode::Extended;
    let patterns = match cfg.mode {
        Mode::Speed => 0,
        Mode::Quick => 3,
        Mode::Extended => 8,
    };
    let total = 1 + levels.len() * 4 + patterns + usize::from(full);
    let mut progress = 0;
    let step = |name: String, p: &mut usize, f: &mut dyn FnMut(Update)| {
        f(Update::Progress {
            phase: name,
            completed: *p,
            total,
        });
        *p += 1;
    };
    step("Подготовка страниц".into(), &mut progress, &mut notify);
    while data.len() < words {
        running(stop)?;
        data.resize((data.len() + CHUNK).min(words), 1u64);
    }
    let repeats = if full { 5 } else { 3 };
    let interval = Duration::from_millis(if full { 22 } else { 8 });
    for (label, n) in levels {
        let buf = &mut data[..n];
        let bytes = n * 8;
        let mut rates = [0.; 4];
        for op in Operation::ALL {
            step(
                format!("{label}: {}", op.label()),
                &mut progress,
                &mut notify,
            );
            let rate = if threads == 1 {
                let mut pass = parallel::kernel(buf, op, stride, stop)?;
                measured(stop, repeats, interval, &mut pass)?
            } else {
                parallel::rate(buf, op, threads, stride, stop, repeats, interval)?
            };
            let value = if op == Operation::Latency {
                1e9 / rate
            } else {
                rate / 1073741824.
            };
            rates[op as usize] = value;
            notify(Update::Reading {
                level: label,
                bytes,
                operation: op,
                value,
            });
        }
        notify(Update::Measurement(ResultRow {
            level: label,
            bytes,
            read: rates[0],
            write: rates[1],
            copy: rates[2],
            latency: rates[3],
        }));
    }
    for pass in 0..patterns {
        step(
            format!("Проверка данных: шаблон {} из {patterns}", pass + 1),
            &mut progress,
            &mut notify,
        );
        for (idx, c) in data.chunks_mut(CHUNK).enumerate() {
            running(stop)?;
            for (j, x) in c.iter_mut().enumerate() {
                *x = pattern(pass, idx * CHUNK + j);
            }
        }
        verify(&data, pass, stop)?;
    }
    if full {
        step(
            "Проверка адресов: March C−".into(),
            &mut progress,
            &mut notify,
        );
        march(&mut data, stop)?;
    }
    running(stop)?;
    notify(Update::Progress {
        phase: "Завершено".into(),
        completed: total,
        total,
    });
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parallel_lanes_measure_one_total_buffer_and_stop_between_operations() {
        let cfg = || Config {
            mode: Mode::Quick,
            memory_bytes: 65536,
            caches: [Some(8192), None, None],
            line_bytes: 64,
        };
        let stop = AtomicBool::new(false);
        let mut results = Vec::new();
        run_with_threads(cfg(), 3, &stop, |u| {
            if let Update::Measurement(r) = u {
                results.push(r)
            }
        })
        .unwrap();
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].bytes, 65536);
        assert!(results.iter().all(|r| {
            [r.read, r.write, r.copy, r.latency]
                .iter()
                .all(|v| v.is_finite() && *v > 0.)
        }));
        let result = run_with_threads(cfg(), 3, &stop, |e| {
            if matches!(e, Update::Reading { .. }) {
                stop.store(true, Ordering::Relaxed)
            }
        });
        assert_eq!(result, Err(Failure::Cancelled));
    }
    #[test]
    fn cancelling_mid_run_never_publishes_success_and_a_new_run_is_independent() {
        let stop = AtomicBool::new(false);
        let mut complete = false;
        let config = || Config {
            mode: Mode::Quick,
            memory_bytes: 65536,
            caches: [None; 3],
            line_bytes: 64,
        };
        let interrupted = run(config(), &stop, |e| {
            if let Update::Progress {
                completed, total, ..
            } = e
            {
                complete |= completed == total;
                if completed == 1 {
                    stop.store(true, Ordering::Relaxed);
                }
            }
        });
        assert_eq!(interrupted, Err(Failure::Cancelled));
        assert!(!complete);
        stop.store(false, Ordering::Relaxed);
        let mut rows = vec![];
        let mut previous = 0;
        run(config(), &stop, |e| match e {
            Update::Reading { .. } => {}
            Update::Measurement(r) => rows.push(r),
            Update::Progress {
                completed, total, ..
            } => {
                assert!(completed >= previous);
                previous = completed;
                complete = completed == total;
            }
        })
        .unwrap();
        assert!(complete);
        assert_eq!(rows.len(), 1);
        let r = &rows[0];
        assert_eq!((r.bytes, r.level), (65536, "Буфер"));
        assert!(
            [r.read, r.write, r.copy, r.latency]
                .iter()
                .all(|v| v.is_finite() && *v > 0.)
        );
    }
    #[test]
    fn speed_emits_buffer_metrics_before_cache_and_does_not_claim_integrity() {
        let mut steps = Vec::new();
        let mut readings = Vec::new();
        run(
            Config {
                mode: Mode::Speed,
                memory_bytes: 32768,
                caches: [Some(4096), None, None],
                line_bytes: 64,
            },
            &false.into(),
            |e| match e {
                Update::Progress {
                    phase,
                    completed,
                    total,
                } => steps.push((phase, completed, total)),
                Update::Reading {
                    level,
                    operation,
                    value,
                    ..
                } => {
                    assert!(value.is_finite() && value > 0.);
                    readings.push((level, operation));
                }
                _ => {}
            },
        )
        .unwrap();
        assert_eq!(&readings[..4], &Operation::ALL.map(|o| ("ОЗУ", o)));
        assert_eq!(&readings[4..], &Operation::ALL.map(|o| ("L1D", o)));
        assert_eq!(steps.last().map(|(_, n, total)| (*n, *total)), Some((9, 9)));
        assert!(!steps.iter().any(|(name, _, _)| name.contains("Проверка")));
    }
    #[test]
    fn latency_chain_visits_every_line_once() {
        let mut b = vec![0; 8 * 157];
        let n = cycle(&mut b, 8, &false.into()).unwrap();
        let mut seen = vec![false; n];
        let mut i = 0;
        for _ in 0..n {
            assert!(!seen[i]);
            seen[i] = true;
            i = b[i * 8] as usize;
        }
        assert_eq!(i, 0);
        assert!(seen.into_iter().all(|x| x));
    }
    #[test]
    fn verification_detects_the_exact_corrupt_word_and_can_cancel() {
        let mut b: Vec<_> = (0..9000).map(|i| pattern(2, i)).collect();
        b[4517] ^= 8;
        assert!(matches!(
            verify(&b, 2, &false.into()),
            Err(Failure::Corrupt { offset: 36136, .. })
        ));
        assert_eq!(march(&mut b, &true.into()), Err(Failure::Cancelled));
    }
}
