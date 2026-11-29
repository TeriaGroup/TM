mod driver;

use super::{Kind, Resource, Series, Unit, pnp, wide_text};
use windows_sys::Win32::System::Power::*;

pub(super) struct Inventory {
    packs: Vec<Pack>,
    system_battery: bool,
}
struct Pack {
    path: Vec<u16>,
    tag: u32,
    info: BATTERY_INFORMATION,
    model: String,
    maker: Option<String>,
}
impl Inventory {
    pub fn read() -> Self {
        let mut paths = pnp::interfaces(&GUID_DEVICE_BATTERY, None);
        paths.sort_unstable();
        paths.dedup();
        let packs = paths.into_iter().filter_map(Pack::read).collect();
        let mut caps = SYSTEM_POWER_CAPABILITIES::default();
        let system_battery = unsafe { GetPwrCapabilities(&mut caps) }
            && caps.SystemBatteriesPresent
            && !caps.BatteriesAreShortTerm;
        Self {
            packs,
            system_battery,
        }
    }
    pub fn sample(&self, resources: &mut Vec<Resource>) {
        let start = resources.len();
        for (index, pack) in self.packs.iter().enumerate() {
            if let Some(r) = pack.sample(index + 1) {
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
impl Pack {
    fn read(path: Vec<u16>) -> Option<Self> {
        let device = pnp::Device::open_read(&path)?;
        let tag = driver::tag(&device)?;
        let info = driver::information(&device, tag)?;
        if !laptop_battery(info.Capabilities) {
            return None;
        }
        let model = driver::text(&device, tag, BatteryDeviceName).unwrap_or_default();
        let maker = driver::text(&device, tag, BatteryManufactureName);
        Some(Self {
            path,
            tag,
            info,
            model,
            maker,
        })
    }
    fn sample(&self, number: usize) -> Option<Resource> {
        let device = pnp::Device::open_read(&self.path)?;
        // The class driver rejects the old tag after removal/replacement.
        let status = driver::status(&device, self.tag)?;
        let seconds = if status.PowerState & BATTERY_DISCHARGING != 0 {
            driver::remaining(&device, self.tag)
        } else {
            None
        };
        Some(self.resource(number, status, seconds))
    }
    fn resource(&self, number: usize, status: BATTERY_STATUS, seconds: Option<u32>) -> Resource {
        let key = format!("battery-{}-{}", wide_text(&self.path), self.tag);
        let mut r = Resource::new(key, format!("Батарея {number}"), &self.model, Kind::Battery);
        let remaining = capacity(status.Capacity);
        let full = capacity(self.info.FullChargedCapacity).filter(|&n| n > 0.);
        let design = capacity(self.info.DesignedCapacity).filter(|&n| n > 0.);
        let percent = remaining.zip(full).map(|(r, f)| (100. * r / f).min(100.));
        charge_series(&mut r, percent);
        let absolute = self.info.Capabilities & BATTERY_CAPACITY_RELATIVE == 0;
        let watts = (absolute && status.Rate != BATTERY_UNKNOWN_RATE as i32)
            .then(|| f64::from(status.Rate) / 1000.);
        r.series.push(Series::new(
            "power",
            "Мощность батареи (+ заряд / − разряд)",
            Unit::Watts,
            watts,
            None,
        ));
        let volts =
            (status.Voltage != BATTERY_UNKNOWN_VOLTAGE).then(|| f64::from(status.Voltage) / 1000.);
        r.series.push(Series::new(
            "voltage",
            "Напряжение батареи",
            Unit::Volts,
            volts,
            None,
        ));
        let charging = status.PowerState & BATTERY_CHARGING != 0;
        let discharging = status.PowerState & BATTERY_DISCHARGING != 0;
        let state = match (charging, discharging) {
            (true, false) => "Заряжается",
            (false, true) => "Разряжается",
            (false, false) if percent == Some(100.) => "Полностью заряжена",
            (false, false) => "Без зарядки и разряда",
            (true, true) => "Не определено",
        };
        r.add("Состояние", state);
        add_power_details(
            &mut r,
            Some(status.PowerState & BATTERY_POWER_ON_LINE != 0),
            status.PowerState & BATTERY_CRITICAL != 0,
            seconds.filter(|_| discharging && !charging),
        );
        if absolute {
            for (label, value) in [
                ("Остаток энергии", remaining),
                ("Ёмкость полной зарядки", full),
                ("Проектная ёмкость", design),
            ] {
                if let Some(mwh) = value {
                    r.add(label, format!("{:.2} Вт·ч", mwh / 1000.).replace('.', ","));
                }
            }
        }
        if let Some((f, d)) = full.zip(design) {
            r.add("Ёмкость от проектной", format!("{:.0} %", f / d * 100.));
        }
        if !matches!(self.info.CycleCount, 0 | u32::MAX) {
            r.add("Циклы зарядки", self.info.CycleCount);
        }
        if let Some(maker) = &self.maker {
            r.add("Производитель", maker);
        }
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
            format!("{} ч {} мин", minutes / 60, minutes % 60)
        } else {
            format!("{minutes} мин")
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
