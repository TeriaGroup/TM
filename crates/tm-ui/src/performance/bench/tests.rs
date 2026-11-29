use super::*;
use egui::accesskit::{Action, ActionRequest, Role};
use tm_windows::performance::Kind;

#[test]
fn cache_results_distinguish_capacity_working_set_and_thread_share() {
    let mut t = Trial::new(
        Settings {
            threads: 32,
            ..Default::default()
        },
        7,
    );
    t.caches = [Some(48 << 10), Some(MIB), Some(96 * MIB)];
    for (level, bytes) in [
        ("Буфер", 256 * MIB),
        ("L1D", 36 << 10),
        ("L2", 768 << 10),
        ("L3", 72 * MIB),
    ] {
        t.reading(level, bytes, Operation::Read, 65.);
    }
    let report = t.report(None);
    for row in [
        "Буфер\t—\t268435456",
        "L1D\t49152\t36864",
        "L2\t1048576\t786432",
        "L3\t100663296\t75497472",
    ] {
        assert!(report.contains(row), "{row}");
    }
    for width in [950., 460.] {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let draw = || {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 720.),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| results(ui, &t, None));
                },
            )
        };
        draw();
        let labels = draw()
            .platform_output
            .accesskit_update
            .unwrap()
            .nodes
            .into_iter()
            .filter_map(|(_, n)| n.value().or(n.label()).map(str::to_string))
            .collect::<Vec<_>>()
            .join("\n");
        for text in [
            "48 КиБ",
            "36,0 КиБ",
            "1 МиБ",
            "768,0 КиБ",
            "24,0 КиБ",
            "96 МиБ",
            "72,0 МиБ",
            "на поток",
            "ГиБ/с",
            "нс",
        ] {
            assert!(labels.contains(text), "{width}: {text}");
        }
    }
    t.caches[2] = None;
    assert!(t.report(None).contains("L3\t—\t75497472"));
}

#[test]
fn comparison_shows_both_completed_modes_for_the_same_total_buffer() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let result = |threads, id| {
        let mut trial = Trial::new(
            Settings {
                threads,
                ..Default::default()
            },
            id,
        );
        trial.reading("Буфер", 256 * MIB, Operation::Read, id as f64 * 10.);
        trial.end = Some((Finish::Complete, Duration::from_secs(1)));
        trial
    };
    let mut bench = Bench {
        current: Some(result(4, 2)),
        history: VecDeque::from([result(1, 1)]),
        ..Default::default()
    };
    let draw = |b: &Bench| {
        ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| b.compare_threads(ui));
        })
        .platform_output
        .accesskit_update
        .unwrap()
        .nodes
        .into_iter()
        .filter_map(|(_, n)| n.value().or(n.label()).map(str::to_string))
        .collect::<Vec<_>>()
    };
    draw(&bench);
    let labels = draw(&bench);
    for text in ["1 поток · №1", "4 пот. · №2", "10,00", "20,00"] {
        assert!(labels.iter().any(|s| s == text), "{text}");
    }
    bench.settings.mib = 64;
    assert!(!draw(&bench).iter().any(|s| s == "4 пот. · №2"));
}

#[test]
fn buffer_advice_changes_only_the_next_run_and_stop_preserves_partial_results() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut memory = Resource {
        key: "ram".into(),
        title: "Память".into(),
        model: String::new(),
        kind: Kind::Memory,
        diagnostics: Default::default(),
        disk_index: None,
        series: vec![],
        details: vec![],
        composition: vec![],
    };
    memory.diagnostics.largest_data_cache = Some(96 * MIB);
    let settings = Settings {
        mode: Mode::Speed,
        mib: 64,
        ..Default::default()
    };
    let mut b = Bench {
        settings,
        available: Some((Instant::now(), Some(2 << 30))),
        ..Default::default()
    };
    let mut old = Trial::new(settings, 1);
    old.end = Some((Finish::Complete, Duration::from_secs(1)));
    b.current = Some(old);
    let frame = |b: &mut Bench, events| {
        ctx.run(
            egui::RawInput {
                events,
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(650., 740.),
                )),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| b.show(ui, &memory, false));
            },
        )
    };
    let click = |out: &egui::FullOutput, label: &str| {
        let id = out
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .find(|(_, n)| n.role() == Role::Button && n.label() == Some(label))
            .map(|(id, _)| *id)
            .unwrap();
        egui::Event::AccessKitActionRequest(ActionRequest {
            action: Action::Click,
            target: id,
            data: None,
        })
    };
    frame(&mut b, vec![]);
    let out = frame(&mut b, vec![]);
    frame(&mut b, vec![click(&out, "Выбрать 128 МиБ для замера ОЗУ")]);
    assert_eq!(b.settings.mib, 128);
    assert!(b.report().contains("64 МиБ"));

    let (tx, rx) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    b.current = Some(Trial::new(b.settings, 2));
    b.run = Some(Run {
        at: Instant::now(),
        rx,
        stop: stop.clone(),
    });
    tx.send(Message::Step(Update::Reading {
        level: "ОЗУ",
        bytes: 128 * MIB,
        operation: Operation::Read,
        value: 25.,
    }))
    .unwrap();
    let out = frame(&mut b, vec![]);
    frame(&mut b, vec![click(&out, "Остановить")]);
    assert!(stop.load(Ordering::Relaxed));
    tx.send(Message::End(
        Err(Failure::Cancelled),
        Duration::from_secs(1),
    ))
    .unwrap();
    b.poll();
    let report = b.report();
    assert!(b.run.is_none() && report.contains("Остановлено") && report.contains("25,00\t—\t—\t—"));
}
