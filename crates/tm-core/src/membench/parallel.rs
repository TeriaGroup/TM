use super::*;
use std::{sync::mpsc, thread};

// The same kernels are timed in both modes. Each lane owns a disjoint buffer.
pub(super) fn kernel<'a>(
    buf: &'a mut [u64],
    op: Operation,
    stride: usize,
    stop: &'a AtomicBool,
) -> Result<impl FnMut() -> Result<usize, Failure> + 'a, Failure> {
    let count = if op == Operation::Latency {
        cycle(buf, stride, stop)?
    } else {
        0
    };
    let mut pos = 0;
    Ok(move || match op {
        Operation::Latency => {
            for i in 0..count {
                if i % 2048 == 0 {
                    running(stop)?;
                }
                pos = buf[pos * stride] as usize;
            }
            black_box(pos);
            Ok(count)
        }
        Operation::Copy => {
            let (a, b) = buf.split_at_mut(buf.len() / 2);
            for (src, dst) in a.chunks(CHUNK).zip(b.chunks_mut(CHUNK)) {
                running(stop)?;
                dst[..src.len()].copy_from_slice(src);
            }
            black_box(b);
            Ok(a.len() * 8)
        }
        Operation::Read | Operation::Write => {
            for chunk in buf.chunks_mut(CHUNK) {
                running(stop)?;
                if op == Operation::Read {
                    black_box(
                        black_box(&*chunk)
                            .iter()
                            .copied()
                            .fold(0u64, u64::wrapping_add),
                    );
                } else {
                    chunk.fill(black_box(0x6765a1e5));
                    black_box(&*chunk);
                }
            }
            Ok(buf.len() * 8)
        }
    })
}

pub(super) fn rate(
    buf: &mut [u64],
    op: Operation,
    threads: usize,
    stride: usize,
    stop: &AtomicBool,
    repeats: usize,
    interval: Duration,
) -> Result<f64, Failure> {
    thread::scope(move |scope| {
        let mut buf = buf;
        let mut lanes = Vec::with_capacity(threads);
        let (ready, prepared) = mpsc::channel();
        for left in (1..=threads).rev() {
            let n = if left == 1 {
                buf.len()
            } else {
                buf.len() / stride / left * stride
            };
            let (part, remaining) = buf.split_at_mut(n);
            buf = remaining;
            let (start, commands) = mpsc::channel::<Instant>();
            let (send, results) = mpsc::channel();
            let ready = ready.clone();
            thread::Builder::new()
                .spawn_scoped(scope, move || {
                    let mut pass = match kernel(part, op, stride, stop) {
                        Ok(pass) => pass,
                        Err(e) => {
                            let _ = ready.send(Err(e));
                            return;
                        }
                    };
                    let warm = pass().map(|_| ());
                    let ok = warm.is_ok();
                    let _ = ready.send(warm);
                    drop(ready);
                    if !ok {
                        return;
                    }
                    for at in commands {
                        let begin = Instant::now();
                        let sample = (|| {
                            let mut count = 0u64;
                            loop {
                                count += pass()? as u64;
                                let end = Instant::now();
                                if end - at >= interval {
                                    return Ok((count, end, end - begin));
                                }
                            }
                        })();
                        if send.send(sample).is_err() {
                            break;
                        }
                    }
                })
                .map_err(|_| Failure::Worker)?;
            lanes.push((start, results));
        }
        drop(ready);
        for _ in 0..threads {
            prepared.recv().map_err(|_| Failure::Worker)??;
        }
        let mut rates = Vec::with_capacity(repeats);
        for _ in 0..repeats {
            running(stop)?;
            let at = Instant::now();
            for (go, _) in &lanes {
                go.send(at).map_err(|_| Failure::Worker)?;
            }
            let mut last = at;
            let mut active = Duration::ZERO;
            let mut total = 0;
            for (_, results) in &lanes {
                let (count, end, dt) = results.recv().map_err(|_| Failure::Worker)??;
                total += count;
                last = last.max(end);
                active += dt;
            }
            // Throughput uses one wall interval. For dependent loads sum the
            // individual lane times so concurrency cannot divide the latency.
            let elapsed = if op == Operation::Latency {
                active
            } else {
                last - at
            };
            rates.push(total as f64 / elapsed.as_secs_f64());
        }
        rates.sort_by(f64::total_cmp);
        Ok(rates[repeats / 2])
    })
}
