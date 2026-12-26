mod driver;

use super::{Kind, Resource, Series, Unit, pnp, wide_text};
use windows_sys::Win32::System::Power::*;

pub(super) struct Inventory {
    slots: Vec<Slot>,
    system_battery: bool,
}
struct Slot {
    path: Vec<u16>,
    detected: Option<(u32, Option<Pack>)>,
}
struct Pack {
    info: BATTERY_INFORMATION,
    model: String,
    maker: Option<String>,
    serial: Option<String>,
    manufacture_date: Option<String>,
}
impl Inventory {
    pub fn read() -> Self {
        let mut paths = pnp::interfaces(&GUID_DEVICE_BATTERY, None);
        paths.sort_unstable();
        paths.dedup();
        let slots = paths
            .into_iter()
            .map(|path| Slot {
                path,
                detected: None,
            })
            .collect();
        let mut caps = SYSTEM_POWER_CAPABILITIES::default();
        let system_battery = unsafe { GetPwrCapabilities(&mut caps) }
            && caps.SystemBatteriesPresent
            && !caps.BatteriesAreShortTerm;
        Self {
            slots,
            system_battery,
        }
    }
    pub fn sample(&mut self, resources: &mut Vec<Resource>) {
        let start = resources.len();
        for slot in &mut self.slots {
            if let Some(r) = slot.sample(resources.len() - start + 1) {
                resources.push(r);
            }
        }
        if resources.len() == start && self.system_battery {
            let mut status = SYSTEM_POWER_STATUS::default();
            if unsafe { GetSystemPowerStatus(&mut status) } != 0
                && let Some(r) = system_summary(status)
            {
                resources.push(r);
            }
        }
    }
}
fn laptop_battery(capabilities: u32) -> bool {
    capabilities & (BATTERY_SYSTEM_BATTERY | BATTERY_IS_SHORT_TERM) == BATTERY_SYSTEM_BATTERY
}
impl Slot {
    fn identify(&mut self, tag: u32, read: impl FnOnce() -> Option<Option<Pack>>) -> Option<&Pack> {
        if self
            .detected
            .as_ref()
            .is_none_or(|(previous, _)| *previous != tag)
        {
            // A successful classification of a UPS/peripheral is cached too.
            self.detected = read().map(|pack| (tag, pack));
        }
        self.detected.as_ref()?.1.as_ref()
    }
    fn sample(&mut self, number: usize) -> Option<Resource> {
        let Some((tag, device)) = pnp::Device::open_read(&self.path)
            .and_then(|device| Some((driver::tag(&device)?, device)))
        else {
            self.detected = None;
            return None;
        };
        let key = pack_key(&self.path, tag);
        let pack = self.identify(tag, || {
            let info = driver::information(&device, tag)?;
            Some(laptop_battery(info.Capabilities).then(|| Pack::read(&device, tag, info)))
        })?;
        let status = driver::status(&device, tag);
        let seconds = status
            .filter(|s| is_discharging(s.PowerState))
            .and_then(|_| driver::remaining(&device, tag));
        let temperature = driver::temperature(&device, tag);
        // Keep a card on a transient status failure, but never publish a removed pack.
        if status.is_none() && driver::tag(&device) != Some(tag) {
            self.detected = None;
            return None;
        }
        Some(pack.resource(key, number, status, seconds, temperature))
    }
}
fn pack_key(path: &[u16], tag: u32) -> String {
    format!("battery-{}-{tag}", wide_text(path))
}
fn is_discharging(state: u32) -> bool {
    state & (BATTERY_CHARGING | BATTERY_DISCHARGING) == BATTERY_DISCHARGING
}
impl Pack {
    fn read(device: &pnp::Device, tag: u32, info: BATTERY_INFORMATION) -> Self {
        Self {
            info,
            model: driver::text(device, tag, BatteryDeviceName).unwrap_or_default(),
            maker: driver::text(device, tag, BatteryManufactureName),
            serial: driver::text(device, tag, BatterySerialNumber),
            manufacture_date: driver::manufacture_date(device, tag),
        }
    }
    fn resource(
        &self,
        key: String,
        number: usize,
        status: Option<BATTERY_STATUS>,
        seconds: Option<u32>,
        temperature: Option<f64>,
    ) -> Resource {
        let mut r = Resource::new(
            key,
            crate::i18n::fmt_tr("Батарея {0}", &[number.to_string()]),
            &self.model,
            Kind::Battery,
        );
        let remaining = status.and_then(|s| capacity(s.Capacity));
        let full = capacity(self.info.FullChargedCapacity).filter(|&n| n > 0.);
        let design = capacity(self.info.DesignedCapacity).filter(|&n| n > 0.);
        let percent = remaining.zip(full).map(|(r, f)| (100. * r / f).min(100.));
        charge_series(&mut r, percent);
        let absolute = self.info.Capabilities & BATTERY_CAPACITY_RELATIVE == 0;
        let watts = status
            .filter(|s| absolute && s.Rate != BATTERY_UNKNOWN_RATE as i32)
            .map(|s| f64::from(s.Rate) / 1000.);
        r.series.push(Series::new(
            "power",
            "Мощность батареи (+ заряд / − разряд)",
            Unit::Watts,
            watts,
            None,
        ));
        let volts = status
            .filter(|s| s.Voltage != BATTERY_UNKNOWN_VOLTAGE)
            .map(|s| f64::from(s.Voltage) / 1000.);
        r.series.push(Series::new(
            "voltage",
            "Напряжение батареи",
            Unit::Volts,
            volts,
            None,
        ));
        r.series.push(Series::new(
            "battery-temp",
            "Температура батареи",
            Unit::Celsius,
            temperature,
            None,
        ));
        let cap_text = |n: f64| {
            if absolute {
                crate::i18n::localize_units(crate::i18n::localize_units(
                    format!("{:.2} Вт·ч", n / 1000.).replace('.', ","),
                ))
            } else {
                crate::i18n::fmt_tr("{0} отн. ед.", &[format!("{n:.0}")])
            }
        };
        for (label, value) in [
            (
                if absolute {
                    "Остаток энергии"
                } else {
                    "Остаток заряда"
                },
                remaining,
            ),
            ("Ёмкость полной зарядки", full),
            ("Проектная ёмкость", design),
        ] {
            r.add(label, value.map_or_else(|| "—".into(), cap_text));
        }
        if !absolute {
            r.add("Единицы ёмкости", "Относительные; Вт·ч и Вт не передаются");
        }
        let retained = full.zip(design).map(|(f, d)| f / d * 100.);
        r.add("Ёмкость от проектной", Unit::Percent.format(retained));
        r.add(
            "Износ (оценка)",
            Unit::Percent.format(retained.map(|p| (100. - p).max(0.))),
        );
        let cycles = self.info.CycleCount;
        r.add(
            "Циклы зарядки",
            if matches!(cycles, 0 | u32::MAX) {
                "—".into()
            } else {
                cycles.to_string()
            },
        );
        r.add(
            "Дата выпуска",
            self.manufacture_date.as_deref().unwrap_or("—"),
        );
        r.add("Производитель", self.maker.as_deref().unwrap_or("—"));
        r.add("Серийный номер", self.serial.as_deref().unwrap_or("—"));
        r.add(
            "Тип",
            match self.info.Technology {
                0 => "Неперезаряжаемая",
                1 => "Перезаряжаемая",
                _ => "—",
            },
        );
        let chemistry = &self.info.Chemistry;
        let end = chemistry
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(chemistry.len());
        if let Ok(s) = std::str::from_utf8(&chemistry[..end])
            && !s.trim().is_empty()
            && s.bytes().all(|b| b.is_ascii_graphic() || b == b' ')
        {
            r.add("Химический состав", s.trim());
        }
        let state = status.map(|s| s.PowerState);
        r.add(
            "Состояние",
            match state.map(|s| s & (BATTERY_CHARGING | BATTERY_DISCHARGING)) {
                None => "Текущие показания недоступны",
                Some(BATTERY_DISCHARGING) => "Разряжается",
                Some(BATTERY_CHARGING) => "Заряжается",
                Some(0) if percent == Some(100.) => "Полностью заряжена",
                Some(0) => "Без зарядки и разряда",
                _ => "Не определено",
            },
        );
        add_power_details(
            &mut r,
            state.map(|s| s & BATTERY_POWER_ON_LINE != 0),
            state.is_some_and(|s| s & BATTERY_CRITICAL != 0),
            seconds.filter(|_| state.is_some_and(is_discharging)),
        );
        for (label, raw) in [
            (
                "Порог предупреждения · критический",
                self.info.DefaultAlert1,
            ),
            ("Порог предупреждения · низкий", self.info.DefaultAlert2),
            ("Резерв заряда контроллера", self.info.CriticalBias),
        ] {
            if let Some(n) = capacity(raw).filter(|&n| n > 0.) {
                r.add(label, cap_text(n));
            }
        }
        r.add("Источник данных", "Контроллер батареи · Windows");
        r
    }
}
fn capacity(n: u32) -> Option<f64> {
    (n != BATTERY_UNKNOWN_CAPACITY).then(|| f64::from(n))
}
fn charge_series(r: &mut Resource, value: Option<f64>) {
    r.series.push(Series::new(
        "charge",
        "Уровень заряда",
        Unit::Percent,
        value,
        Some(100.),
    ));
}
fn add_power_details(r: &mut Resource, online: Option<bool>, critical: bool, seconds: Option<u32>) {
    r.add(
        "Внешнее питание",
        match online {
            Some(true) => "Подключено",
            Some(false) => "Отключено",
            None => "Неизвестно",
        },
    );
    if critical {
        r.add("Предупреждение", "Критический заряд");
    }
    if let Some(s) = seconds.filter(|&s| s != BATTERY_UNKNOWN_TIME) {
        let minutes = s.div_ceil(60);
        let time = if minutes >= 60 {
            crate::i18n::fmt_tr(
                "{0} ч {1} мин",
                &[(minutes / 60).to_string(), (minutes % 60).to_string()],
            )
        } else {
            crate::i18n::fmt_tr("{0} мин", &[minutes.to_string()])
        };
        r.add("Оставшееся время (оценка)", time);
    }
}
fn system_summary(status: SYSTEM_POWER_STATUS) -> Option<Resource> {
    let flags = status.BatteryFlag;
    let percent = (status.BatteryLifePercent <= 100).then(|| f64::from(status.BatteryLifePercent));
    if (flags != 255 && flags & 128 != 0) || (flags == 255 && percent.is_none()) {
        return None;
    }
    let mut r = Resource::new(
        "battery-system",
        "Батарея · сводка Windows",
        "",
        Kind::Battery,
    );
    charge_series(&mut r, percent);
    let online = match status.ACLineStatus {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    };
    let charging = flags != 255 && flags & 8 != 0;
    let state = match (charging, online) {
        (true, _) => "Заряжается",
        (false, Some(false)) => "От батареи",
        (false, Some(true)) => "От сети",
        _ => "Не определено",
    };
    r.add("Состояние", state);
    add_power_details(
        &mut r,
        online,
        flags != 255 && flags & 4 != 0,
        (online == Some(false) && !charging).then_some(status.BatteryLifeTime),
    );
    r.add(
        "Источник данных",
        "Общие сведения Windows; показания отдельных батарей недоступны",
    );
    Some(r)
}

#[cfg(test)]
mod tests;
