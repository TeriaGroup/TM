use super::*;
use crate::performance::regression::{resource, sample};
use eframe::egui;
use tm_windows::performance::{Unit, paging::ProcessMemory};

fn process(name: &str, pid: u32, born: u64, bytes: u64) -> ProcessMemory {
    ProcessMemory {
        name: name.into(),
        key: tm_core::ProcessKey {
            pid,
            created_at: Some(born),
        },
        commit: Some(bytes),
        private_ws: Some(bytes / 2),
        page_io: None,
        breakdown: None,
    }
}
#[test]
fn five_minute_deltas_group_lifetimes_and_do_not_turn_missing_values_into_zero() {
    let mut history = growth::History::default();
    let at = Instant::now();
    let old = [
        process("Browser.exe", 4, 10, 200),
        process("Large.exe", 5, 50, 800),
        process("Exit.exe", 6, 10, 10),
    ];
    let mut new = vec![
        process("browser.exe", 4, 20, 400),
        process("Browser.exe", 8, 23, 60),
        old[1].clone(),
    ];
    new[2].private_ws = None;
    history.ingest(at, &old);
    history.ingest(at + Duration::from_secs(299), &new);
    history.ingest(at + Duration::from_secs(301), &new);
    let (span, rows) = history.compare().unwrap();
    assert_eq!(span.as_secs(), 301);
    assert_eq!(
        (rows[0].commit, rows[0].resident, rows[0].new),
        (Some(260), Some(130), Some(2))
    );
    assert_eq!(rows[1].resident, None);
    assert_eq!(rows[2].commit, Some(-10));
    history.ingest(at + Duration::from_secs(302), &[]);
    assert!(history.compare().is_none());
    history.ingest(at + Duration::from_secs(700), &new);
    assert!(history.compare().is_none());
}
#[test]
fn pressure_requires_continuity_and_reports_ram_and_commit_separately() {
    let mut r = Recorder::default();
    let at = Instant::now();
    let mut ram = resource("ram", Kind::Memory);
    ram.series[0].key = "used".into();
    ram.series[0].limit = Some(100.);
    let mut s = sample(at, vec![ram]);
    s.paging.limit = Some(100);
    let mut tick = |sec, ram, commit| {
        s.at = at + Duration::from_secs(sec);
        s.resources[0].series[0].value = ram;
        s.paging.commit = commit;
        r.ingest(&s);
        r.pressure(s.at)
    };
    assert!(tick(0, Some(95.), Some(80)).is_none());
    assert!(tick(9, Some(96.), Some(95)).is_none());
    assert!(
        tick(10, Some(96.), Some(95))
            .unwrap()
            .contains("физической")
    );
    assert!(tick(19, Some(97.), Some(95)).unwrap().contains("и запаса"));
    assert!(tick(20, None, Some(95)).unwrap().contains("лимита"));
    assert!(tick(31, Some(99.), Some(99)).is_none());
    assert!(tick(32, Some(10.), None).is_none());
    assert!(r.pressure(at + MINUTE).is_none());
}
#[test]
fn journal_deduplicates_service_frames_and_expires_unavailable_intervals() {
    let at = Instant::now();
    let mut r = Recorder::default();
    let mut s = sample(at, vec![]);
    s.paging.publication_ms = Some(42);
    r.ingest(&s);
    s.at += Duration::from_secs(1);
    r.ingest(&s);
    assert_eq!(r.journal.len(), 1);
    s.at += MINUTE;
    s.paging.publication_ms = None;
    s.paging.io = IoStatus::Incomplete;
    r.ingest(&s);
    assert_eq!(r.journal.len(), 1);
    let v = r.journal.front().unwrap();
    assert_eq!(v.status, IoStatus::Incomplete);
    assert!(v.total.is_none() && v.issuers.is_empty());
}
#[test]
fn marker_captures_both_wings_even_when_a_sample_is_published_late() {
    let start = Instant::now();
    let mut cpu = resource("cpu", Kind::Cpu);
    cpu.series[0].key = "core-0-1".into();
    cpu.series[0].label = "ЦП 1".into();
    cpu.series[0].unit = Unit::Percent;
    let mut gpu = resource("gpu", Kind::Gpu);
    gpu.series[0].key = "busy".into();
    gpu.series[0].unit = Unit::Percent;
    let mut disk = resource("disk", Kind::Disk);
    disk.diagnostics.disk_latency_ms = Some(19.5);
    let mut s = sample(start, vec![cpu, gpu, disk]);
    let mut r = Recorder::default();
    r.ingest(&s);
    let mark = start + Duration::from_secs(16);
    s.at = mark - WING;
    r.ingest(&s);
    r.mark(mark);
    r.mark(mark + Duration::from_secs(1));
    for at in [
        mark - Duration::from_secs(1),
        mark,
        mark + WING,
        mark + WING + MINUTE,
    ] {
        s.at = at;
        r.ingest(&s);
    }
    assert_eq!(r.episodes.len(), 1);
    let e = &r.episodes[0];
    assert_eq!(
        e.points.iter().map(|p| e.seconds(p.at)).collect::<Vec<_>>(),
        [-15., -1., 0., 15.]
    );
    let text = e.report();
    for key in [
        "ЦП 1",
        "gpu",
        "отклик",
        "Доступно ОЗУ",
        "Чтение подкачки",
        "Запись подкачки",
        "19.5",
        "—",
    ] {
        assert!(text.contains(key), "{key}");
    }
    let cols = text.lines().next().unwrap().split('\t').count();
    assert!(text.lines().all(|s| s.split('\t').count() == cols));
    let tmp = tempfile::tempdir().unwrap();
    let first = e.save_in(tmp.path()).unwrap();
    let second = e.save_in(tmp.path()).unwrap();
    assert_ne!(first, second);
    assert_eq!(std::fs::read_to_string(&first).unwrap(), text);
    assert!(e.save_in(&first).is_err());
}

#[test]
fn selecting_a_peak_recovers_its_measured_volume_and_issuers_after_traffic_stops() {
    use egui::accesskit::{Action, ActionRequest};
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let at = Instant::now();
    let total = FileRate {
        read: 1024. * 1024.,
        write: 512. * 1024.,
        ..Default::default()
    };
    let mut ui_view = View::default();
    let source = Shared::default();
    {
        let mut r = source.lock().unwrap();
        r.last = Some(at);
        r.journal.push_back(Arc::new(Interval {
            at: at - Duration::from_secs(1),
            duration: Some(Duration::from_secs(2)),
            total: Some(total),
            status: IoStatus::Live,
            issuers: vec![
                (
                    "System (4)".into(),
                    FileRate {
                        read: total.read,
                        ..Default::default()
                    },
                ),
                (
                    "Неизвестный инициатор".into(),
                    FileRate {
                        write: total.write,
                        ..Default::default()
                    },
                ),
            ],
        }));
        r.journal.push_back(Arc::new(Interval {
            at,
            duration: None,
            total: Some(FileRate::default()),
            status: IoStatus::Live,
            issuers: vec![],
        }));
    }
    let mut draw = |events| {
        ctx.run(
            egui::RawInput {
                events,
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900., 720.),
                )),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| ui_view.show(ui, &source, false));
            },
        )
        .platform_output
        .accesskit_update
        .unwrap()
    };
    draw(vec![]);
    let tree = draw(vec![]);
    let id = tree
        .nodes
        .iter()
        .find(|(_, n)| n.label() == Some("Наибольший обмен"))
        .unwrap()
        .0;
    let event = egui::Event::AccessKitActionRequest(ActionRequest {
        action: Action::Click,
        target: id,
        data: None,
    });
    let peak = draw(vec![event])
        .nodes
        .into_iter()
        .filter_map(|(_, n)| n.value().or(n.label()).map(str::to_string))
        .collect::<Vec<_>>()
        .join("\n");
    for text in [
        "2,0 МиБ",
        "1,0 МиБ",
        "System (4)",
        "Неизвестный инициатор",
        "интервал 2,00 с",
    ] {
        assert!(peak.contains(text), "{text}");
    }
}

#[test]
fn paused_worker_archives_on_deadline_and_flushes_a_partial_episode_on_exit() {
    let tmp = tempfile::tempdir().unwrap();
    let worker = crate::worker::Worker::new(egui::Context::default(), None, false, |_| {}).unwrap();
    // This command runs after the initial monitor sample and does not advance it.
    let barrier = || {
        worker
            .check_hotspot()
            .unwrap()
            .recv_timeout(Duration::from_secs(30))
            .unwrap()
    };
    barrier();
    let recorder = worker.recorder.clone();
    let at = worker.take().unwrap().hardware.at;
    let expired = at - WING - Duration::from_secs(1);
    {
        let mut book = recorder.lock().unwrap();
        book.directory = Some(tmp.path().to_path_buf());
        book.recent.push_front(Arc::new(episode::Point {
            at: expired,
            values: vec![("ОЗУ".into(), Unit::Bytes, Some(42.))],
        }));
        book.mark(expired);
    }
    barrier();
    assert!(
        worker.take().is_none(),
        "saving a recording must not resume sampling"
    );
    {
        let mut book = recorder.lock().unwrap();
        let path = book.episodes[0].saved.as_ref().unwrap().as_ref().unwrap();
        assert!(std::fs::read_to_string(path).unwrap().contains("42"));
        book.mark(at);
    }
    drop(worker);
    let book = recorder.lock().unwrap();
    let path = book.episodes[0].saved.as_ref().unwrap().as_ref().unwrap();
    assert!(
        std::fs::read_to_string(path)
            .unwrap()
            .contains("Доступно ОЗУ")
    );
    assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 2);
}

#[test]
fn compare_window_and_episode_summary_and_verdict_cover_key_states() {
    let at = Instant::now();
    let mut history = growth::History::default();
    let old = [process("app.exe", 1, 10, 100 * 1024 * 1024)];
    let mid = [process("app.exe", 1, 10, 160 * 1024 * 1024)];
    let latest = [process("app.exe", 1, 10, 260 * 1024 * 1024)];
    history.ingest(at, &old);
    history.ingest(at + Duration::from_secs(120), &mid);
    history.ingest(at + Duration::from_secs(180), &latest);

    let (span_1m, rows_1m) = history.compare_window(Duration::from_secs(60)).unwrap();
    assert_eq!(span_1m.as_secs(), 60);
    assert_eq!(rows_1m[0].commit, Some(100 * 1024 * 1024));
    assert_eq!(rows_1m[0].current_commit, Some(260 * 1024 * 1024));

    let (span_full, rows_full) = history.compare_window(Duration::MAX).unwrap();
    assert_eq!(span_full.as_secs(), 180);
    assert_eq!(rows_full[0].commit, Some(160 * 1024 * 1024));

    let ep = episode::Episode {
        stamp: "test".into(),
        saved: None,
        mark: at,
        points: vec![
            Arc::new(episode::Point {
                at,
                values: vec![
                    ("ЦП · Использование".into(), Unit::Percent, Some(25.0)),
                    ("Доступно ОЗУ".into(), Unit::Bytes, Some(16.0)),
                    ("Диск 1 · отклик (d1)".into(), Unit::Milliseconds, Some(5.2)),
                    ("Чтение подкачки".into(), Unit::BytesPerSecond, Some(10.0)),
                    ("Запись подкачки".into(), Unit::BytesPerSecond, Some(20.0)),
                ],
            }),
            Arc::new(episode::Point {
                at: at + Duration::from_secs(1),
                values: vec![
                    ("ЦП · Использование".into(), Unit::Percent, Some(88.0)),
                    ("Доступно ОЗУ".into(), Unit::Bytes, Some(4.0)),
                    (
                        "Диск 1 · отклик (d1)".into(),
                        Unit::Milliseconds,
                        Some(42.5),
                    ),
                    ("Чтение подкачки".into(), Unit::BytesPerSecond, Some(50.0)),
                    ("Запись подкачки".into(), Unit::BytesPerSecond, Some(10.0)),
                ],
            }),
        ],
    };
    let es = ep.summary();
    assert_eq!(es.peak_cpu, Some(88.0));
    assert_eq!(es.min_avail_ram, Some(4.0));
    assert_eq!(es.peak_disk_ms, Some(42.5));
    assert_eq!(es.peak_page_io, Some(60.0));

    let mut book = Recorder::default();
    book.summary = LiveSummary {
        ram_used: Some(10),
        ram_total: Some(100),
        commit_used: Some(20),
        commit_limit: Some(100),
        ..Default::default()
    };
    let (_, ok_title, _) = view::health_verdict(&book, at, None);
    assert!(ok_title.contains("норме"));

    let (_, grow_title, _) = view::health_verdict(&book, at, Some(("leak.exe", 600 * 1024 * 1024)));
    assert!(grow_title.contains("быстро набирает"));
}
