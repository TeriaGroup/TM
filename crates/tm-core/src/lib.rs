use std::cmp::Ordering;
use std::collections::HashMap;
use std::time::Instant;
pub mod membench;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct ProcessKey {
    pub pid: u32,
    pub created_at: Option<u64>,
}

#[derive(Clone, Debug)]
pub struct ProcessReading {
    pub key: ProcessKey,
    pub name: String,
    /// Total kernel and user CPU time in 100-nanosecond ticks.
    pub cpu_ticks: Option<u64>,
    pub memory_bytes: Option<u64>,
}

#[derive(Clone, Debug)]
pub struct ProcessRow {
    pub key: ProcessKey,
    pub name: String,
    pub cpu_percent: Option<f64>,
    pub memory_bytes: Option<u64>,
}

#[derive(Default)]
pub struct Sampler {
    last_sample: Option<Instant>,
    last_ticks: HashMap<ProcessKey, u64>,
}

impl Sampler {
    pub fn update(
        &mut self,
        readings: Vec<ProcessReading>,
        now: Instant,
        logical_cpus: u32,
    ) -> Vec<ProcessRow> {
        let available_ticks = self
            .last_sample
            .and_then(|last| now.checked_duration_since(last))
            .map(|elapsed| elapsed.as_secs_f64() * 10_000_000.0 * f64::from(logical_cpus))
            .filter(|capacity| *capacity > 0.0);

        let mut next_ticks = HashMap::with_capacity(readings.len());
        let mut rows = Vec::with_capacity(readings.len());
        for process in readings {
            let cpu_percent = process.cpu_ticks.and_then(|ticks| {
                // Without the creation time a reused PID could join two different processes.
                process.key.created_at?;
                next_ticks.insert(process.key, ticks);
                let delta = ticks.checked_sub(*self.last_ticks.get(&process.key)?)?;
                Some((100.0 * delta as f64 / available_ticks?).min(100.0))
            });
            rows.push(ProcessRow {
                key: process.key,
                name: process.name,
                cpu_percent,
                memory_bytes: process.memory_bytes,
            });
        }
        self.last_sample = Some(now);
        self.last_ticks = next_ticks;
        rows
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Column {
    Name,
    Pid,
    Cpu,
    Memory,
}

pub fn visible_indices(
    rows: &[ProcessRow],
    query: &str,
    column: Column,
    descending: bool,
) -> Vec<usize> {
    let query = query.trim().to_lowercase();
    let pid_query = !query.is_empty() && query.bytes().all(|byte| byte.is_ascii_digit());
    let mut indices: Vec<_> = rows
        .iter()
        .enumerate()
        .filter(|(_, row)| {
            query.is_empty()
                || row.name.to_lowercase().contains(&query)
                || (pid_query && row.key.pid.to_string().contains(&query))
        })
        .map(|(index, _)| index)
        .collect();
    let direction = |ordering: Ordering| {
        if descending {
            ordering.reverse()
        } else {
            ordering
        }
    };
    match column {
        Column::Name => {
            if descending {
                indices.sort_by_cached_key(|&i| std::cmp::Reverse(rows[i].name.to_lowercase()));
            } else {
                indices.sort_by_cached_key(|&i| rows[i].name.to_lowercase());
            }
        }
        Column::Pid => indices.sort_by(|&a, &b| direction(rows[a].key.pid.cmp(&rows[b].key.pid))),
        Column::Cpu => indices.sort_by(|&a, &b| {
            compare_available(rows[a].cpu_percent, rows[b].cpu_percent, |a, b| {
                direction(a.total_cmp(&b))
            })
        }),
        Column::Memory => indices.sort_by(|&a, &b| {
            compare_available(rows[a].memory_bytes, rows[b].memory_bytes, |a, b| {
                direction(a.cmp(&b))
            })
        }),
    }
    indices
}

fn compare_available<T>(
    left: Option<T>,
    right: Option<T>,
    compare: impl FnOnce(T, T) -> Ordering,
) -> Ordering {
    match (left, right) {
        (Some(a), Some(b)) => compare(a, b),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

#[cfg(test)]
mod tests;
