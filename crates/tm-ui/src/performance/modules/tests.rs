use super::*;
use eframe::egui::{
    CentralPanel, Context, Event, OutputCommand, Pos2, RawInput, Rect,
    accesskit::{Action, ActionRequest, Role},
};
use tm_windows::performance::Kind;

#[test]
fn controller_screen_and_copy_keep_live_ratios_channels_firmware_and_profiles_distinct() {
    use tm_windows::performance::{
        Series, Unit,
        diagnostics::Sensor,
        memory::{PMIC_SOURCE, SMU_SOURCE, UMC_SOURCE, spd},
    };
    let mut r = Resource {
        key: "ram".into(),
        title: "Память".into(),
        kind: Kind::Memory,
        model: String::new(),
        disk_index: None,
        diagnostics: Default::default(),
        series: vec![],
        details: vec![],
        composition: vec![],
    };
    r.diagnostics.modules = vec![Dimm {
        handle: 1,
        locator: "DIMM B2".into(),
        part: "Test".into(),
        configured: Some(6000),
        ..Default::default()
    }]
    .into();
    r.diagnostics.spd = vec![spd::Module {
        slot: "SPD 1 / 0x51".into(),
        part: "Test".into(),
        serial: String::new(),
        rows: vec![(
            "EXPO №1".into(),
            "6000 МТ/с · 38–38–38–78 · VDD 1250 мВ".into(),
        )],
    }]
    .into();
    for (key, label, unit, v, source) in [
        ("ram-smu-MCLK", "MCLK", Unit::Mhz, 3000., SMU_SOURCE),
        ("ram-smu-UCLK", "UCLK", Unit::Mhz, 1500., SMU_SOURCE),
        ("ram-smu-FCLK", "FCLK", Unit::Mhz, 2000., SMU_SOURCE),
        ("ram-smu-VSOC", "VDDCR_SOC", Unit::Volts, 1.125, SMU_SOURCE),
        (
            "ram-pmic-SPD 1 / 0x51-VDD",
            "VDD",
            Unit::Volts,
            1.2,
            PMIC_SOURCE,
        ),
        (
            "timing-umc-A-CL",
            "CL · канал A",
            Unit::Cycles,
            30.,
            UMC_SOURCE,
        ),
        (
            "timing-umc-B-CL",
            "CL · канал B",
            Unit::Cycles,
            32.,
            UMC_SOURCE,
        ),
        (
            "timing-umc-B-tREFI",
            "tREFI · канал B",
            Unit::Cycles,
            65535.,
            UMC_SOURCE,
        ),
        ("timing-CL", "CL", Unit::Cycles, 34., "TM · AMD UEFI"),
        ("bios-CL", "CL", Unit::Cycles, 38., "TM · AMD UEFI"),
    ] {
        r.diagnostics.sensors.push(Sensor {
            series: Series {
                key: key.into(),
                label: label.into(),
                unit,
                value: Some(v),
                limit: None,
            },
            source,
        });
    }
    let ctx = Context::default();
    ctx.enable_accesskit();
    r.diagnostics.memory_live_until =
        Some(std::time::Instant::now() + std::time::Duration::from_secs(10));
    let mut view = Modules::default();
    let mut draw = |events| {
        ctx.run(
            RawInput {
                events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(350., 2200.))),
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().show(ctx, |ui| view.show(ui, &r));
            },
        )
    };
    draw(vec![]);
    let out = draw(vec![]);
    let nodes = &out.platform_output.accesskit_update.as_ref().unwrap().nodes;
    for text in [
        "6 : 3 : 4",
        "Вторичные тайминги",
        "65535 такт.",
        "1,200 В",
        "Тайминги по данным UEFI",
    ] {
        assert!(
            nodes
                .iter()
                .any(|(_, n)| n.label() == Some(text) || n.value() == Some(text)),
            "{text}"
        );
    }
    let target = nodes
        .iter()
        .find(|(_, n)| n.label() == Some("Копировать слоты"))
        .unwrap()
        .0;
    let out = draw(vec![Event::AccessKitActionRequest(ActionRequest {
        target,
        action: Action::Click,
        data: None,
    })]);
    let copied = out
        .platform_output
        .commands
        .iter()
        .find_map(|v| {
            if let OutputCommand::CopyText(s) = v {
                Some(s.as_str())
            } else {
                None
            }
        })
        .unwrap();
    for expected in [
        "MCLK : UCLK : FCLK\t6 : 3 : 4",
        "VDDCR_SOC\t1,125 В",
        "SPD 1 / 0x51 · VDD\t1,200 В",
        "SPD 1 / 0x51 · VDDQ\t—",
        "CL\t30 такт.\t32 такт.",
        "tREFI\t—\t65535 такт.",
        "Тайминги по данным UEFI · TM · AMD UEFI\r\nCL\t34 такт.",
        "Настройки UEFI · TM · AMD UEFI\r\nCL\t38 такт.",
        "EXPO №1\t6000 МТ/с",
    ] {
        assert!(copied.contains(expected), "{expected}");
    }
    r.diagnostics
        .sensors
        .iter_mut()
        .find(|s| s.series.key == "ram-smu-FCLK")
        .unwrap()
        .series
        .value = Some(2001.);
    assert!(
        view.report(&r)
            .contains("MCLK : UCLK : FCLK\t≈ 1 : 0,500 : 0,667")
    );
    r.diagnostics
        .sensors
        .retain(|s| s.series.key != "ram-smu-MCLK");
    let partial = view.report(&r);
    assert!(
        partial.contains("MCLK · память\t—")
            && partial.contains("MCLK : UCLK : FCLK\t—")
            && partial.contains("EXPO №1")
    );
    r.diagnostics.memory_live_until =
        Some(std::time::Instant::now() - std::time::Duration::from_secs(1));
    let stale = view.report(&r);
    assert!(
        !stale.contains("1500 МГц")
            && !stale.contains("1,200 В")
            && !stale.contains("65535 такт.")
            && stale.contains("EXPO №1")
    );
    r.diagnostics.modules = Default::default();
    // The previous copy shows «Скопировано» for 1.5 s; inspect the normal button afterwards.
    let later = ctx.input(|i| i.time) + 2.;
    let out = ctx.run(
        RawInput {
            time: Some(later),
            ..Default::default()
        },
        |ctx| {
            CentralPanel::default().show(ctx, |ui| view.show(ui, &r));
        },
    );
    assert!(
        out.platform_output
            .accesskit_update
            .unwrap()
            .nodes
            .iter()
            .any(|(_, n)| n.label() == Some("Копировать показания"))
    );
}

#[test]
fn choosing_an_empty_socket_and_reordering_firmware_rows_keeps_copy_on_its_handle() {
    let installed = Dimm {
        handle: 52,
        locator: "B2".into(),
        maker: "Kingston".into(),
        part: "Test RAM".into(),
        capacity: Some(32 << 30),
        configured: Some(4800),
        ..Default::default()
    };
    let empty = Dimm {
        handle: 21,
        locator: "A1".into(),
        empty: true,
        ..Default::default()
    };
    let mut r = Resource {
        key: "ram".into(),
        title: "Память".into(),
        kind: Kind::Memory,
        model: String::new(),
        disk_index: None,
        diagnostics: Default::default(),
        series: vec![],
        details: vec![],
        composition: vec![],
    };
    r.diagnostics.modules = vec![empty.clone(), installed.clone()].into();
    let ctx = Context::default();
    ctx.enable_accesskit();
    let mut view = Modules::default();
    let draw = |view: &mut Modules, r: &Resource, width, events| {
        ctx.run(
            RawInput {
                events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(width, 1300.))),
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().show(ctx, |ui| view.show(ui, r));
            },
        )
    };
    let click = |out: &egui::FullOutput, name| {
        let target = out
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .find(|(_, n)| n.label() == Some(name))
            .unwrap_or_else(|| panic!("missing {name}"))
            .0;
        Event::AccessKitActionRequest(ActionRequest {
            target,
            action: Action::Click,
            data: None,
        })
    };
    let _ = draw(&mut view, &r, 880., vec![]);
    let full = draw(&mut view, &r, 880., vec![]);
    assert_eq!(view.selected, Some(installed.handle));
    let event = click(&full, "Слот 1: A1 · Пусто");
    draw(&mut view, &r, 880., vec![event]);
    assert_eq!(view.selected, Some(empty.handle));
    let no_slots = Resource {
        diagnostics: Default::default(),
        ..r.clone()
    };
    draw(&mut view, &no_slots, 280., vec![]);
    assert_eq!(view.selected, Some(empty.handle));
    r.diagnostics.modules = vec![installed, empty.clone()].into();
    let frame = draw(&mut view, &r, 280., vec![]);
    let nodes = &frame
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes;
    assert!(
        nodes.iter().any(
            |(_, n)| n.value() == Some("Свободный слот") || n.label() == Some("Свободный слот")
        )
    );
    let copied = draw(&mut view, &r, 280., vec![click(&frame, "Копировать слоты")]);
    let text = copied
        .platform_output
        .commands
        .iter()
        .find_map(|c| {
            if let OutputCommand::CopyText(s) = c {
                Some(s)
            } else {
                None
            }
        })
        .unwrap();
    assert!(
        text.contains("Слот\tA1")
            && text.contains("Состояние\tПусто")
            && !text.contains("Test RAM")
            && !text.contains("SPD")
    );
    assert_eq!(view.selected, Some(empty.handle));
    let combo = nodes
        .iter()
        .find(|(_, n)| n.role() == Role::ComboBox)
        .unwrap()
        .0;
    let menu = draw(
        &mut view,
        &r,
        280.,
        vec![Event::AccessKitActionRequest(ActionRequest {
            target: combo,
            action: Action::Click,
            data: None,
        })],
    );
    draw(&mut view, &r, 280., vec![click(&menu, "1 · B2 · 32,0 ГиБ")]);
    assert_eq!(view.selected, Some(52));
    assert!(view.report(&r).contains("Настроенная скорость\t4800 МТ/с"));
}
