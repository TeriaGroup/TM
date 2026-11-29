use super::*;

fn pack() -> Pack {
    Pack {
        path: "slot-a\0".encode_utf16().collect(),
        tag: 7,
        model: "Pack A".into(),
        maker: None,
        info: BATTERY_INFORMATION {
            Capabilities: BATTERY_SYSTEM_BATTERY,
            FullChargedCapacity: 48_000,
            DesignedCapacity: 60_000,
            Chemistry: *b"LION",
            CycleCount: 230,
            ..Default::default()
        },
    }
}
fn detail<'a>(r: &'a Resource, key: &str) -> Option<&'a str> {
    r.details
        .iter()
        .find(|(label, _)| label == key)
        .map(|(_, s)| s.as_str())
}
fn values(r: &Resource) -> Vec<Option<f64>> {
    r.series.iter().map(|s| s.value).collect()
}
#[test]
fn signed_rate_charge_and_voltage_use_independent_units_and_pack_capacity() {
    let p = pack();
    let status = BATTERY_STATUS {
        PowerState: BATTERY_DISCHARGING,
        Capacity: 12_000,
        Voltage: 11_840,
        Rate: -16_500,
    };
    let r = p.resource(1, status, Some(5400));
    assert_eq!(values(&r), [Some(25.), Some(-16.5), Some(11.84)]);
    assert_eq!(detail(&r, "Состояние"), Some("Разряжается"));
    assert_eq!(detail(&r, "Ёмкость от проектной"), Some("80 %"));
    assert_eq!(detail(&r, "Ёмкость полной зарядки"), Some("48,00 Вт·ч"));
    assert_eq!(detail(&r, "Остаток энергии"), Some("12,00 Вт·ч"));
    assert_eq!(detail(&r, "Оставшееся время (оценка)"), Some("1 ч 30 мин"));
    assert_eq!(detail(&r, "Циклы зарядки"), Some("230"));
    let r = p.resource(
        1,
        BATTERY_STATUS {
            PowerState: BATTERY_CHARGING | BATTERY_POWER_ON_LINE,
            Rate: 8125,
            ..status
        },
        Some(200),
    );
    assert_eq!(values(&r)[1], Some(8.125));
    assert_eq!(detail(&r, "Состояние"), Some("Заряжается"));
    assert_eq!(detail(&r, "Внешнее питание"), Some("Подключено"));
    assert_eq!(detail(&r, "Оставшееся время (оценка)"), None);
}
#[test]
fn idle_critical_unknown_and_relative_are_not_interchangeable() {
    let mut p = pack();
    let mut status = BATTERY_STATUS {
        PowerState: BATTERY_POWER_ON_LINE,
        Capacity: 48_000,
        Voltage: 12_000,
        Rate: 0,
    };
    let r = p.resource(1, status, None);
    assert_eq!(detail(&r, "Состояние"), Some("Полностью заряжена"));
    assert_eq!(values(&r)[1], Some(0.));
    status.Capacity = 36_000;
    assert_eq!(
        detail(&p.resource(1, status, None), "Состояние"),
        Some("Без зарядки и разряда")
    );
    p.info.Capabilities |= BATTERY_CAPACITY_RELATIVE;
    let r = p.resource(1, status, None);
    assert_eq!(values(&r), [Some(75.), None, Some(12.)]);
    assert!(detail(&r, "Проектная ёмкость").is_none());
    assert_eq!(detail(&r, "Ёмкость от проектной"), Some("80 %"));
    status.PowerState = BATTERY_DISCHARGING | BATTERY_CRITICAL;
    status.Capacity = 0;
    let r = p.resource(1, status, Some(BATTERY_UNKNOWN_TIME));
    assert_eq!(values(&r)[0], Some(0.));
    assert!(detail(&r, "Предупреждение").is_some());
    assert!(detail(&r, "Оставшееся время (оценка)").is_none());
    p.info.Capabilities = BATTERY_SYSTEM_BATTERY;
    p.info.CycleCount = 0;
    p.info.FullChargedCapacity = 0;
    status.Rate = BATTERY_UNKNOWN_RATE as i32;
    status.Voltage = BATTERY_UNKNOWN_VOLTAGE;
    status.Capacity = BATTERY_UNKNOWN_CAPACITY;
    let r = p.resource(1, status, None);
    assert_eq!(values(&r), [None, None, None]);
    assert!(detail(&r, "Циклы зарядки").is_none());
    assert!(detail(&r, "Ёмкость от проектной").is_none());
}
#[test]
fn filter_ups_and_peripherals_and_separate_same_model_packs_and_replacements() {
    assert!(laptop_battery(
        BATTERY_SYSTEM_BATTERY | BATTERY_CAPACITY_RELATIVE
    ));
    for flags in [
        0,
        BATTERY_IS_SHORT_TERM,
        BATTERY_SYSTEM_BATTERY | BATTERY_IS_SHORT_TERM,
    ] {
        assert!(!laptop_battery(flags));
    }
    let mut p = pack();
    let status = BATTERY_STATUS::default();
    let a = p.resource(1, status, None).key;
    p.tag += 1;
    assert_ne!(a, p.resource(1, status, None).key);
    p.tag -= 1;
    p.path = "slot-b\0".encode_utf16().collect();
    assert_ne!(a, p.resource(2, status, None).key);
}
#[test]
fn class_driver_reply_rejects_truncation_and_decodes_negative_rate() {
    let bytes: Vec<_> = [BATTERY_DISCHARGING, 0, 12_000, (-8000i32) as u32]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
    assert!(driver::decode_status(&bytes[..15]).is_none());
    assert_eq!(driver::decode_status(&bytes).unwrap().Rate, -8000);
    let bytes: Vec<_> = [
        BATTERY_SYSTEM_BATTERY,
        1,
        u32::from_le_bytes(*b"NiMH"),
        51_000,
        42_000,
        0,
        0,
        0,
        105,
    ]
    .into_iter()
    .flat_map(u32::to_le_bytes)
    .collect();
    assert!(driver::decode_information(&bytes[..35]).is_none());
    let info = driver::decode_information(&bytes).unwrap();
    assert_eq!(info.Chemistry, *b"NiMH");
    assert_eq!(info.DesignedCapacity, 51_000);
    assert_eq!(info.FullChargedCapacity, 42_000);
    assert_eq!(info.CycleCount, 105);
}
#[test]
fn system_fallback_never_assigns_totals_to_an_individual_battery() {
    let mut s = SYSTEM_POWER_STATUS {
        ACLineStatus: 0,
        BatteryFlag: 4,
        BatteryLifePercent: 3,
        BatteryLifeTime: 300,
        ..Default::default()
    };
    let r = system_summary(s).unwrap();
    assert_eq!(r.key, "battery-system");
    assert_eq!(values(&r), [Some(3.)]);
    assert_eq!(detail(&r, "Оставшееся время (оценка)"), Some("5 мин"));
    s.ACLineStatus = 1;
    s.BatteryFlag = 8;
    assert_eq!(
        detail(&system_summary(s).unwrap(), "Состояние"),
        Some("Заряжается")
    );
    s.BatteryFlag = 255;
    assert!(detail(&system_summary(s).unwrap(), "Предупреждение").is_none());
    s.BatteryLifePercent = 255;
    assert!(system_summary(s).is_none());
    s.BatteryFlag = 128;
    s.BatteryLifePercent = 100;
    assert!(system_summary(s).is_none());
}
