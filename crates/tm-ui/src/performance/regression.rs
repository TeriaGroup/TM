use super::*;
use egui::{CentralPanel, Context, Pos2, RawInput, Shape};
use std::time::Duration;
pub(super) fn resource(key: &str, kind: Kind) -> Resource {
    Resource {
        key: key.into(),
        kind,
        title: format!("Устройство {key}"),
        model: "Проверка".into(),
        diagnostics: Default::default(),
        disk_index: None,
        details: vec![],
        composition: vec![],
        series: vec![Series {
            key: "primary".into(),
            label: "Датчик".into(),
            unit: Unit::Celsius,
            limit: None,
            value: Some(9.),
        }],
    }
}
#[test]
fn battery_search_history_and_copy_include_controller_details_and_optional_temperature() {
    let mut pack = resource("battery-a", Kind::Battery);
    pack.title = "Батарея 1".into();
    pack.series = [
        ("charge", "Уровень заряда", Unit::Percent, Some(60.)),
        ("power", "Мощность батареи", Unit::Watts, Some(-9.5)),
        ("voltage", "Напряжение", Unit::Volts, None),
        (
            "battery-temp",
            "Температура батареи",
            Unit::Celsius,
            Some(26.5),
        ),
    ]
    .map(|(key, label, unit, value)| Series {
        key: key.into(),
        label: label.into(),
        unit,
        value,
        limit: None,
    })
    .into();
    pack.details.extend([
        ("Состояние".into(), "Разряжается".into()),
        ("Дата выпуска".into(), "29.02.2024".into()),
        ("Ёмкость полной зарядки".into(), "48,00 Вт·ч".into()),
    ]);
    let cpu = resource("cpu", Kind::Cpu);
    let mut p = Performance::default();
    let at = Instant::now();
    p.ingest(sample(at, vec![cpu.clone(), pack.clone()]));
    let mut query = "аккумулятор".into();
    ui_frame(&Context::default(), 820., |ui| {
        p.show_filtered(ui, &mut query)
    });
    assert_eq!(p.selected, pack.key);
    let report = copy_resource(&pack);
    assert!(report.contains("Мощность батареи\t-9,5 Вт") && report.contains("Напряжение\t—"));
    assert!(report.contains("Дата выпуска\t29.02.2024"));
    assert!(report.contains("Ёмкость полной зарядки\t48,00 Вт·ч"));
    assert!(report.contains("Температура батареи\t26,5 °C"));
    pack.series[1].value = None;
    p.ingest(sample(
        at + Duration::from_secs(1),
        vec![cpu.clone(), pack.clone()],
    ));
    assert_eq!(battery_plots(&pack, &p.history, false).len(), 3);
    assert_eq!(battery_plots(&pack, &p.history, true)[0].key, "charge");
    assert_eq!(p.history[&pack.key]["power"].back().unwrap().1, None);
    p.ingest(sample(at + Duration::from_secs(2), vec![cpu]));
    assert!(!p.history.contains_key(&pack.key));
}
#[test]
fn device_filter_restores_selection_and_shortcuts_resolve_the_exact_live_device() {
    use crate::shell::Destination;
    let ctx = Context::default();
    let mut p = Performance::default();
    let at = Instant::now();
    let mut gpu = resource("gpu-long-key", Kind::Gpu);
    gpu.model = "NVIDIA RTX 5080".into();
    let ram = resource("ram", Kind::Memory);
    p.ingest(sample(
        at,
        vec![resource("cpu", Kind::Cpu), gpu, ram.clone()],
    ));
    let mut q = "5080 nvidia".into();
    ui_frame(&ctx, 820., |ui| p.show_filtered(ui, &mut q));
    assert_eq!(p.selected, "gpu-long-key");
    q.clear();
    ui_frame(&ctx, 820., |ui| p.show_filtered(ui, &mut q));
    assert_eq!(p.selected, "cpu");
    p.summary = true;
    p.frozen = Some((p.latest.as_ref().unwrap().clone(), p.history.clone()));
    assert!(p.open_device("ram", Destination::Modules));
    assert_eq!(p.paging.tab, paging::Tab::Modules);
    assert!(!p.summary && p.frozen.is_none());
    p.ingest(sample(at + Duration::from_secs(1), vec![ram]));
    assert!(!p.open_device("gpu-long-key", Destination::Sensors));
    assert!(!p.open_device("ram", Destination::Smart));
    assert_eq!(p.selected, "ram");
}
#[test]
fn removing_the_viewed_gpu_reports_its_identity_and_never_reuses_its_sensor_view() {
    use crate::shell::Destination;
    let t = Instant::now();
    let cpu = resource("cpu", Kind::Cpu);
    let mut p = Performance::default();
    p.ingest(sample(t, vec![cpu.clone(), resource("gpu-a", Kind::Gpu)]));
    assert!(p.open_device("gpu-a", Destination::Sensors));
    p.ingest(sample(
        t + Duration::from_secs(1),
        vec![cpu, resource("gpu-b", Kind::Gpu)],
    ));
    let ctx = Context::default();
    let out = ui_frame(&ctx, 800., |ui| p.show(ui));
    assert!(labels(&out).iter().any(|t| t.contains("gpu-a")));
    assert_eq!(p.selected, "cpu");
    assert!(p.open_device("gpu-b", Destination::Overview));
    let out = ui_frame(&ctx, 800., |ui| p.show(ui));
    assert!(!labels(&out).contains(&"Устройство недоступно"));
}
#[test]
fn invalid_saved_graph_period_cannot_remove_the_time_axis() {
    let mut p = Performance::default();
    p.apply_preferences(GraphPreferences {
        seconds: 0,
        grid: false,
        mini_graphs: false,
        summary: true,
    });
    let prefs = p.preferences();
    assert_eq!(prefs.seconds, 60);
    assert!(!prefs.grid && !prefs.mini_graphs && prefs.summary);
}
#[test]
fn profile_and_memory_test_commands_resolve_the_selected_snapshot() {
    use crate::shell::Destination;
    use tm_windows::performance::diagnostics::Fact;
    let mut a = resource("gpu-a", Kind::Gpu);
    std::sync::Arc::make_mut(&mut a.diagnostics.profile).push(Fact {
        group: "Адаптер",
        label: "ID PCI (VEN:DEV)".into(),
        value: "1002:1111".into(),
        source: "DXGI",
    });
    let mut b = resource("gpu-b", Kind::Gpu);
    std::sync::Arc::make_mut(&mut b.diagnostics.profile).push(Fact {
        group: "Адаптер",
        label: "ID PCI (VEN:DEV)".into(),
        value: "10DE:2222".into(),
        source: "DXGI",
    });
    let mut p = Performance::default();
    p.ingest(sample(
        Instant::now(),
        vec![a, b, resource("ram", Kind::Memory)],
    ));
    for (key, expected, other) in [
        ("gpu-a", "1002:1111", "10DE:2222"),
        ("gpu-b", "10DE:2222", "1002:1111"),
    ] {
        assert!(p.open_device(key, Destination::Profile));
        assert_eq!(p.lab.selected(Kind::Gpu), lab::Tab::Profile);
        let selected = p
            .latest
            .as_ref()
            .unwrap()
            .resources
            .iter()
            .find(|r| r.key == p.selected)
            .unwrap();
        let report = profile::report(selected);
        assert!(report.contains(expected) && report.contains("DXGI") && !report.contains(other));
        for label in [
            "Resizable BAR",
            "OpenCL",
            "DirectML",
            "UEFI (VBIOS)",
            "Транзисторы",
        ] {
            assert_eq!(
                report.matches(&format!("{label}\tНе определено\t")).count(),
                1
            );
        }
    }
    assert!(!p.open_device("gpu-b", Destination::MemoryTest));
    assert!(p.open_device("ram", Destination::MemoryTest));
    assert_eq!(p.paging.tab, paging::Tab::Test);
}
#[test]
fn sensor_unit_filter_limits_the_graph_and_rows_without_hiding_the_device() {
    use egui::accesskit::{Action, ActionRequest, Role};
    let mut p = Performance::default();
    let mut gpu = resource("test-gpu", Kind::Gpu);
    for (key, label, unit, value) in [
        ("a-temp", "T.sample", Unit::Celsius, 57.),
        ("b-volts", "V.sample", Unit::Volts, 1.058),
    ] {
        gpu.diagnostics
            .sensors
            .push(tm_windows::performance::diagnostics::Sensor {
                series: Series {
                    key: key.into(),
                    label: label.into(),
                    unit,
                    value: Some(value),
                    limit: None,
                },
                source: "Example source",
            });
    }
    p.ingest(sample(Instant::now(), vec![gpu]));
    assert!(p.open_device("test-gpu", crate::shell::Destination::Sensors));
    let ctx = Context::default();
    ctx.enable_accesskit();
    let mut frame = |events| {
        ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(980., 720.))),
                events,
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().show(ctx, |ui| p.show(ui));
            },
        )
    };
    let click = |out: &egui::FullOutput, role: Role, label: &str| {
        let id = out
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .find(|(_, n)| n.role() == role && n.label() == Some(label))
            .unwrap()
            .0;
        egui::Event::AccessKitActionRequest(ActionRequest {
            action: Action::Click,
            target: id,
            data: None,
        })
    };
    frame(vec![]);
    let out = frame(vec![]);
    let menu = frame(vec![click(
        &out,
        Role::ComboBox,
        "Физическая величина датчика",
    )]);
    frame(vec![click(&menu, Role::Button, "Напряжение")]);
    let out = frame(vec![]);
    let text = labels(&out);
    assert!(text.contains(&"V.sample") && text.contains(&"1,058 В") && !text.contains(&"T.sample"));
    assert_eq!(p.selected, "test-gpu");
}
pub(super) fn sample(at: Instant, rs: Vec<Resource>) -> Snapshot {
    Snapshot {
        at,
        resources: rs,
        paging: Default::default(),
        accelerators: Default::default(),
        cpu_percent: None,
        memory_percent: None,
        disk_percent: None,
        network_percent: None,
    }
}
#[test]
fn ram_inventory_lists_empty_sockets_and_never_copies_another_dimms_spd_for_one() {
    use tm_windows::performance::memory::{Dimm, spd};
    let view = modules::Modules::default();
    let mut r = resource("ram", Kind::Memory);
    let empty = Dimm {
        handle: 4,
        locator: "A1".into(),
        empty: true,
        ..Default::default()
    };
    let installed = Dimm {
        handle: 7,
        locator: "A2".into(),
        part: "TestPart".into(),
        ..Default::default()
    };
    r.diagnostics.modules = vec![empty.clone(), installed].into();
    r.diagnostics.spd = vec![spd::Module {
        part: "TestPart".into(),
        serial: String::new(),
        slot: "SPD0".into(),
        rows: vec![("JEDEC".into(), "profile".into())],
    }]
    .into();
    let mixed = view.report(&r);
    assert!(mixed.contains("A1 · Пусто") && mixed.contains("A2 · Занят · ёмкость неизвестна"));
    assert!(mixed.contains("Слот\tA2") && mixed.contains("SPD · SPD0"));
    r.diagnostics.modules = vec![empty].into();
    let vacant = view.report(&r);
    assert!(vacant.contains("Слот\tA1") && vacant.contains("Состояние\tПусто"));
    assert!(!vacant.contains("SPD") && !vacant.contains("Производитель"));
}
#[test]
fn sensor_history_restarts_on_source_change_even_after_a_gap() {
    let at = Instant::now();
    let mut perf = Performance::default();
    let frame = |dt, source: Option<&'static str>, v| {
        let mut r = resource("gpu", Kind::Gpu);
        if let Some(source) = source {
            let mut series = r.series[0].clone();
            series.key = "gpu-hotspot".into();
            series.value = Some(v);
            r.diagnostics
                .sensors
                .push(tm_windows::performance::diagnostics::Sensor { series, source });
        }
        sample(at + Duration::from_secs(dt), vec![r])
    };
    perf.ingest(frame(0, Some("driver"), 40.));
    perf.ingest(frame(1, None, 0.));
    perf.ingest(frame(2, Some("driver"), 45.));
    assert_eq!(perf.history["gpu"]["gpu-hotspot"].len(), 3);
    perf.ingest(frame(3, None, 0.));
    perf.ingest(frame(4, Some("TM · NVIDIA / PawnIO"), 62.));
    let history = &perf.history["gpu"]["gpu-hotspot"];
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].1, Some(62.));
}
fn ui_frame(ctx: &Context, width: f32, f: impl FnOnce(&mut Ui)) -> egui::FullOutput {
    ctx.begin_pass(RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(width, 430.))),
        ..Default::default()
    });
    CentralPanel::default().show(ctx, f);
    ctx.end_pass()
}
#[test]
fn slot_width_stays_fixed_when_an_empty_slot_removes_the_long_details() {
    use egui::accesskit::{Action, ActionRequest, Role};
    use tm_windows::performance::memory::Dimm;
    let ctx = Context::default();
    ctx.enable_accesskit();
    let mut p = Performance::default();
    let mut ram = resource("ram", Kind::Memory);
    ram.diagnostics.modules = vec![
        Dimm {
            handle: 1,
            empty: true,
            locator: "A1".into(),
            ..Default::default()
        },
        Dimm {
            handle: 2,
            capacity: Some(32 << 30),
            ..Default::default()
        },
    ]
    .into();
    p.ingest(sample(Instant::now(), vec![ram]));
    assert!(p.open_device("ram", crate::shell::Destination::Modules));
    let mut frame = |t: f64, events| {
        let out = ctx.run(
            RawInput {
                time: Some(t),
                events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1100., 650.))),
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().show(ctx, |ui| p.show(ui));
            },
        );
        out.platform_output
            .accesskit_update
            .unwrap()
            .nodes
            .into_iter()
            .find(|(_, n)| {
                n.role() == Role::RadioButton && n.label().is_some_and(|s| s.starts_with("Слот 1:"))
            })
            .unwrap()
    };
    for t in 0..4 {
        frame(t as f64, vec![]);
    }
    let (id, occupied) = frame(4., vec![]);
    frame(
        5.,
        vec![egui::Event::AccessKitActionRequest(ActionRequest {
            target: id,
            action: Action::Click,
            data: None,
        })],
    );
    for t in 6..9 {
        frame(t as f64, vec![]);
    }
    let (_, empty) = frame(9., vec![]);
    assert_eq!(occupied.bounds().unwrap(), empty.bounds().unwrap());
}
fn labels(out: &egui::FullOutput) -> Vec<&str> {
    out.shapes
        .iter()
        .filter_map(|s| {
            if let Shape::Text(t) = &s.shape {
                Some(t.galley.job.text.as_str())
            } else {
                None
            }
        })
        .collect()
}
#[test]
fn memory_overview_fits_desktop_and_can_still_scroll_in_a_short_window() {
    let ctx = Context::default();
    let mut ram = resource("ram", Kind::Memory);
    ram.series[0].label = "Использование памяти".into();
    ram.composition = vec![("Используется", 31.), ("Доступно", 30.)];
    ram.details = [
        "Доступно",
        "Кэшировано",
        "Выделено",
        "Системный кэш",
        "Выгружаемый пул",
        "Невыгружаемый пул",
        "Установлено",
        "Зарезервировано аппаратно",
        "Скорость",
        "Использовано гнёзд",
        "Форм-фактор",
    ]
    .into_iter()
    .map(|k| (k.into(), "Значение".into()))
    .collect();
    let mut p = Performance::default();
    p.ingest(sample(Instant::now(), vec![ram]));
    let mut time = 0.;
    let mut draw = |width, height, events| {
        time += 0.2;
        ctx.run(
            RawInput {
                time: Some(time),
                events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(width, height))),
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().show(ctx, |ui| p.show(ui));
            },
        )
    };
    let y = |out: &egui::FullOutput| {
        out.shapes.iter().find_map(|s| match &s.shape {
            Shape::Text(t) if t.galley.job.text == "Форм-фактор" => Some(t.pos.y),
            _ => None,
        })
    };
    let wheel = |x, y| {
        vec![
            egui::Event::PointerMoved(egui::pos2(x, y)),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0., -600.),
                modifiers: egui::Modifiers::NONE,
            },
        ]
    };
    for _ in 0..5 {
        draw(1440., 900., vec![]);
    }
    let before = y(&draw(1440., 900., vec![]));
    draw(1440., 900., wheel(1000., 500.));
    let after = y(&draw(1440., 900., vec![]));
    assert!(
        before.is_some() && before == after,
        "desktop last row moved: {before:?} -> {after:?}"
    );
    for _ in 0..5 {
        draw(640., 330., vec![]);
    }
    assert!(y(&draw(640., 330., vec![])).is_none());
    for _ in 0..5 {
        draw(640., 330., wheel(460., 240.));
    }
    assert!(
        y(&draw(640., 330., vec![])).is_some(),
        "last row unreachable"
    );
}
#[test]
fn signed_temperature_samples_do_not_collapse_at_the_zero_baseline() {
    let at = Instant::now();
    let r = resource("cpu", Kind::Cpu);
    let theme = Theme::for_resource(Kind::Cpu, true);
    let points = History::from([
        (at - Duration::from_secs(2), Some(-8.)),
        (at - Duration::from_secs(1), None),
        (at, Some(-2.)),
    ]);
    let c = Chart {
        series: vec![(&r.series[0], Some(&points))],
        at,
        span: 30.,
        theme,
        grid: false,
    };
    let out = ui_frame(&Context::default(), 450., |ui| c.plot(ui, 140.));
    let y: Vec<_> = out
        .shapes
        .iter()
        .filter_map(|s| {
            if let Shape::Circle(p) = &s.shape
                && p.fill == theme.line
            {
                Some(p.center.y)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(y.len(), 2);
    assert!(y[0] > y[1] + 12., "signed coordinates: {y:?}");
}
#[test]
fn missing_graph_is_distinguishable_from_zero_load() {
    let at = Instant::now();
    let r = resource("cpu", Kind::Cpu);
    let h = History::from([(at, None)]);
    let chart = Chart {
        series: vec![(&r.series[0], Some(&h))],
        at,
        span: 30.,
        theme: Theme::for_resource(Kind::Cpu, true),
        grid: true,
    };
    let out = ui_frame(&Context::default(), 380., |ui| chart.plot(ui, 100.));
    assert!(labels(&out).contains(&"Нет замеров"));
}
#[test]
fn a_missing_device_does_not_leave_the_details_pane_blank() {
    let at = Instant::now();
    let mut p = Performance::default();
    p.ingest(sample(at, vec![resource("gpu0", Kind::Gpu)]));
    let ctx = Context::default();
    let out = ui_frame(&ctx, 800., |ui| p.show(ui));
    assert_eq!(p.selected, "gpu0");
    assert!(labels(&out).contains(&"Датчик"));
}
#[test]
fn an_empty_inventory_explains_why_no_device_can_be_selected() {
    let mut p = Performance::default();
    p.ingest(sample(Instant::now(), vec![]));
    let out = ui_frame(&Context::default(), 800., |ui| p.show(ui));
    assert!(
        labels(&out)
            .iter()
            .any(|t| t.contains("не вернула устройств"))
    );
}
#[test]
fn a_device_with_no_series_can_still_show_its_static_properties() {
    let mut r = resource("cpu", Kind::Cpu);
    r.series.clear();
    r.details.push(("Сокет".into(), "Тестовый сокет".into()));
    let mut p = Performance::default();
    p.ingest(sample(Instant::now(), vec![r]));
    let ctx = Context::default();
    ui_frame(&ctx, 800., |ui| p.show(ui));
    let out = ui_frame(&ctx, 800., |ui| p.show(ui));
    assert!(
        labels(&out).contains(&"Тестовый сокет"),
        "{:?}",
        labels(&out)
    );
}
#[test]
fn a_disk_with_only_an_activity_counter_does_not_build_an_empty_chart() {
    let r = resource("disk1", Kind::Disk);
    let mut p = Performance::default();
    p.selected = r.key.clone();
    p.ingest(sample(Instant::now(), vec![r]));
    let out = ui_frame(&Context::default(), 800., |ui| p.show(ui));
    assert!(labels(&out).contains(&"Датчик"));
}
#[test]
fn brief_channel_loss_leaves_a_gap_and_preserves_the_left_side_of_the_plot() {
    let t = Instant::now();
    let mut r = resource("cpu", Kind::Cpu);
    let mut p = Performance::default();
    p.ingest(sample(t, vec![r.clone()]));
    r.series.clear();
    p.ingest(sample(t + Duration::from_secs(1), vec![r]));
    assert_eq!(
        p.history["cpu"]
            .get("primary")
            .map(|h| h.iter().map(|p| p.1).collect::<Vec<_>>()),
        Some(vec![Some(9.), None])
    );
}
#[test]
fn delayed_samples_do_not_rewind_the_visible_timeline() {
    let t = Instant::now();
    let mut p = Performance::default();
    let r = resource("cpu", Kind::Cpu);
    p.ingest(sample(t, vec![r.clone()]));
    p.ingest(sample(t - Duration::from_secs(10), vec![r]));
    assert_eq!(p.latest.unwrap().at, t);
}
#[test]
fn memory_labels_use_binary_units() {
    assert_eq!(Unit::Bytes.format(Some(1_048_576.)), "1,0 МиБ");
    assert_eq!(Unit::BytesPerSecond.format(Some(1024.)), "1,0 КиБ/с");
}
#[test]
fn activity_smaller_than_half_a_percent_is_still_visible() {
    assert_ne!(
        Unit::Percent.format(Some(0.22)),
        Unit::Percent.format(Some(0.))
    );
}
#[test]
fn unbound_spd_still_appears_in_the_report_with_its_actual_slot() {
    let mut r = resource("ram", Kind::Memory);
    r.diagnostics.spd = vec![tm_windows::performance::memory::spd::Module {
        slot: "bus 56".into(),
        part: "P1".into(),
        serial: "".into(),
        rows: vec![("JEDEC".into(), "3200 MT/s".into())],
    }]
    .into();
    let text = modules::Modules::default().report(&r);
    assert!(text.contains("bus 56") && text.contains("3200 MT/s"));
    assert!(!text.contains("SMBIOS"));
}
#[test]
fn smart_reports_preserve_the_critical_warning_shown_in_the_panel() {
    let s = tm_windows::performance::diagnostics::Smart {
        source: "NVMe",
        sampled: Instant::now(),
        warning: Some(true),
        temperatures: Default::default(),
        values: vec![],
        attributes: vec![],
    };
    assert!(lab::smart_report(&s, &s.temperatures).contains("предупреждение"));
}

#[test]
fn disk_temperatures_reach_overview_smart_and_copied_reports_with_or_without_a_health_log() {
    use crate::shell::Destination;
    use egui::accesskit::{Action, ActionRequest};
    use tm_windows::performance::diagnostics::{DiskTemperature, Smart};
    for has_log in [false, true] {
        let mut disk = resource("test-ssd", Kind::Disk);
        disk.diagnostics.disk_temperatures = [
            (
                0,
                DiskTemperature {
                    celsius: 46,
                    source: "Windows",
                },
            ),
            (
                1,
                DiskTemperature {
                    celsius: 46,
                    source: "Windows",
                },
            ),
            (
                3,
                DiskTemperature {
                    celsius: 50,
                    source: "Firmware",
                },
            ),
        ]
        .into();
        if has_log {
            disk.diagnostics.smart = Some(std::sync::Arc::new(Smart {
                source: "SMART",
                sampled: Instant::now(),
                warning: Some(true),
                temperatures: Default::default(),
                values: vec![("Наработка, ч".into(), "123".into())],
                attributes: vec![],
            }));
        } else {
            disk.diagnostics.smart_note = Some("Журнал недоступен");
        }
        let check = |report: &str| {
            for row in [
                "Общая температура\t46 °C\tWindows",
                "Датчик температуры 1\t46 °C\tWindows",
                "Датчик температуры 3\t50 °C\tFirmware",
            ] {
                assert_eq!(report.matches(row).count(), 1, "{report}");
            }
            assert!(!report.contains("Датчик температуры 2"));
            assert_eq!(report.contains("Наработка, ч"), has_log);
        };
        check(&copy_resource(&disk));
        let mut p = Performance::default();
        p.ingest(sample(Instant::now(), vec![disk]));
        let ctx = Context::default();
        ctx.enable_accesskit();
        let frame = |p: &mut Performance, events| {
            ctx.run(
                RawInput {
                    events,
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1000., 850.))),
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().show(ctx, |ui| p.show(ui));
                },
            )
        };
        for dest in [Destination::Overview, Destination::Smart] {
            assert!(p.open_device("test-ssd", dest));
            frame(&mut p, vec![]);
            let out = frame(&mut p, vec![]);
            let nodes = out.platform_output.accesskit_update.unwrap().nodes;
            let has = |label: &str| {
                nodes
                    .iter()
                    .any(|(_, n)| n.label() == Some(label) || n.value() == Some(label))
            };
            assert!(
                has("Общая температура")
                    && has("Датчик температуры 1")
                    && has("Датчик температуры 3")
            );
            assert!(has("46 °C") && has("50 °C") && !has("Датчик температуры 2"));
            assert!(has("Датчик температуры 3: 50 °C. Пояснение"));
            if matches!(dest, Destination::Smart) {
                assert_eq!(has("Журнал недоступен"), !has_log);
                if has_log {
                    let id = nodes
                        .iter()
                        .find(|(_, n)| n.label() == Some("Копировать SMART"))
                        .unwrap()
                        .0;
                    let out = frame(
                        &mut p,
                        vec![egui::Event::AccessKitActionRequest(ActionRequest {
                            action: Action::Click,
                            target: id,
                            data: None,
                        })],
                    );
                    let text = out
                        .platform_output
                        .commands
                        .iter()
                        .find_map(|cmd| match cmd {
                            egui::OutputCommand::CopyText(s) => Some(s),
                            _ => None,
                        })
                        .unwrap();
                    check(text);
                }
            }
        }
    }
}
#[test]
fn a_long_adapter_title_leaves_the_view_menu_on_the_same_line() {
    let mut r = resource("net", Kind::Network);
    r.title = "Виртуальный сетевой адаптер ".repeat(7);
    let title = r.title.clone();
    let mut p = Performance::default();
    p.selected = r.key.clone();
    p.ingest(sample(Instant::now(), vec![r]));
    let ctx = Context::default();
    crate::fonts(&ctx);
    ui_frame(&ctx, 410., |ui| p.show(ui));
    let out = ui_frame(&ctx, 410., |ui| p.show(ui));
    let text = |label: &str| {
        out.shapes
            .iter()
            .rev()
            .find_map(|s| {
                if let Shape::Text(t) = &s.shape
                    && t.galley.job.text == label
                {
                    Some(t.galley.rect.translate(t.pos.to_vec2()))
                } else {
                    None
                }
            })
            .unwrap()
    };
    let a = text(&title);
    let b = text("Вид");
    assert!(
        a.right() + 2. <= b.left() && a.top() < b.center().y && b.center().y < a.bottom(),
        "{a:?} {b:?}"
    );
}
#[test]
fn repeating_a_timestamp_replaces_its_point_instead_of_drawing_a_vertical_spike() {
    let t = Instant::now();
    let mut r = resource("cpu", Kind::Cpu);
    let mut p = Performance::default();
    p.ingest(sample(t, vec![r.clone()]));
    r.series[0].value = Some(27.);
    p.ingest(sample(t, vec![r]));
    assert_eq!(p.history["cpu"]["primary"], History::from([(t, Some(27.))]));
}
#[test]
fn invalid_sample_is_a_gap_not_a_plotted_reading() {
    let t = Instant::now();
    let mut r = resource("cpu", Kind::Cpu);
    r.series[0].value = Some(f64::NAN);
    let mut p = Performance::default();
    p.ingest(sample(t, vec![r]));
    assert_eq!(p.history["cpu"]["primary"].back(), Some(&(t, None)));
}
#[test]
fn cpu_view_does_not_stay_on_a_disappeared_numa_topology() {
    let mut p = Performance {
        cpu_mode: CpuView::Numa,
        ..Default::default()
    };
    let r = resource("cpu", Kind::Cpu);
    p.ingest(sample(Instant::now(), vec![r]));
    ui_frame(&Context::default(), 860., |ui| p.show(ui));
    assert!(p.cpu_mode == CpuView::Overall);
}
#[test]
fn a_stale_snapshot_is_not_labelled_as_the_current_time() {
    let mut p = Performance::default();
    p.ingest(sample(
        Instant::now() - Duration::from_secs(20),
        vec![resource("cpu", Kind::Cpu)],
    ));
    let ctx = Context::default();
    ui_frame(&ctx, 800., |ui| p.show(ui));
    let out = ui_frame(&ctx, 800., |ui| p.show(ui));
    assert!(labels(&out).contains(&"На момент снимка"));
    assert!(!labels(&out).contains(&"Сейчас"));
}
#[test]
fn disappearing_sensor_does_not_tell_the_user_to_choose_another_from_an_empty_list() {
    use tm_windows::performance::diagnostics::Sensor;
    let ctx = Context::default();
    let mut view = lab::Views::default();
    let mut r = resource("gpu0", Kind::Gpu);
    let at = Instant::now();
    r.diagnostics.sensors.push(Sensor {
        series: r.series[0].clone(),
        source: "Test",
    });
    let h = Histories::default();
    let mut ws = PerformanceWorkspace::default();
    let snap = sample(at, vec![r.clone()]);
    ui_frame(&ctx, 680., |ui| {
        view.sensors(ui, &r, &h, at, 30, true, &mut ws, &snap)
    });
    r.diagnostics.sensors.clear();
    let snap = sample(at, vec![r.clone()]);
    let out = ui_frame(&ctx, 680., |ui| {
        view.sensors(ui, &r, &h, at, 30, true, &mut ws, &snap)
    });
    assert!(
        !labels(&out)
            .iter()
            .any(|s| s.contains("Можно выбрать другой"))
    );
    assert!(labels(&out).contains(&"Нет доступных каналов для графика."));
}
#[test]
fn missing_board_power_does_not_hide_a_measured_scoped_power_sensor() {
    use tm_windows::performance::diagnostics::Sensor;
    let mut p = Performance::default();
    let mut r = resource("gpu0", Kind::Gpu);
    for (key, v) in [("gpu-power", None), ("gpu-gfx-power", Some(36.))] {
        r.diagnostics.sensors.push(Sensor {
            series: Series {
                key: key.into(),
                label: key.into(),
                unit: Unit::Watts,
                value: v,
                limit: None,
            },
            source: "Example",
        });
    }
    p.selected = r.key.clone();
    p.ingest(sample(Instant::now(), vec![r]));
    let ctx = Context::default();
    ui_frame(&ctx, 1100., |ui| p.show(ui));
    let out = ui_frame(&ctx, 1100., |ui| p.show(ui));
    assert!(labels(&out).iter().any(|s| s.contains("36,0 Вт GFX")));
}
