use super::*;
use std::time::Duration;

fn reading(pid: u32, created_at: Option<u64>, ticks: u64) -> ProcessReading {
    ProcessReading {
        key: ProcessKey { pid, created_at },
        name: String::from("example.exe"),
        cpu_ticks: Some(ticks),
        memory_bytes: Some(2048),
    }
}

#[test]
fn cpu_is_normalized_to_all_logical_processors() {
    let mut sampler = Sampler::default();
    let now = Instant::now();
    let first = sampler.update(vec![reading(8, Some(10), 500)], now, 4);
    assert_eq!(first[0].cpu_percent, None);
    let second = sampler.update(
        vec![reading(8, Some(10), 10_000_500)],
        now + Duration::from_secs(2),
        4,
    );
    assert_eq!(second[0].cpu_percent, Some(12.5));
    assert_eq!(second[0].memory_bytes, Some(2048));
}

#[test]
fn recycled_and_unidentified_processes_do_not_inherit_cpu_time() {
    let mut sampler = Sampler::default();
    let now = Instant::now();
    sampler.update(vec![reading(8, Some(10), 0), reading(12, None, 0)], now, 2);
    let rows = sampler.update(
        vec![reading(8, Some(11), 1_000), reading(12, None, 1_000)],
        now + Duration::from_secs(1),
        2,
    );
    assert!(rows.iter().all(|row| row.cpu_percent.is_none()));
}

fn row(pid: u32, name: &str, cpu: Option<f64>, memory: Option<u64>) -> ProcessRow {
    ProcessRow {
        key: ProcessKey {
            pid,
            created_at: Some(100),
        },
        name: name.into(),
        cpu_percent: cpu,
        memory_bytes: memory,
    }
}

#[test]
fn filter_by_unicode_name_or_pid_and_sort_numerically() {
    let rows = [
        row(123, "ИгРа", None, None),
        row(12, "ИГРА", None, None),
        row(3, "app.exe", None, None),
    ];
    assert_eq!(visible_indices(&rows, " игра ", Column::Pid, false), [1, 0]);
    assert_eq!(visible_indices(&rows, "123", Column::Name, false), [0]);
}

#[test]
fn unavailable_measurements_sort_last_in_both_directions() {
    let rows = [
        row(9, "a", None, None),
        row(4, "b", Some(2.5), Some(8)),
        row(2, "c", Some(20.0), Some(1)),
    ];
    assert_eq!(visible_indices(&rows, "", Column::Cpu, true), [2, 1, 0]);
    assert_eq!(visible_indices(&rows, "", Column::Cpu, false), [1, 2, 0]);
    assert_eq!(visible_indices(&rows, "", Column::Memory, true), [1, 2, 0]);
    assert_eq!(visible_indices(&rows, "", Column::Memory, false), [2, 1, 0]);
}
