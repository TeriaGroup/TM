use super::{Device, Interface, property, smart, temperature};
use crate::performance::diagnostics::{Diagnostics, DiskTemperatures, Smart};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows_sys::Win32::{
    Storage::FileSystem::{
        BusTypeAta, BusTypeRAID, BusTypeSas, BusTypeSata, BusTypeScsi, STORAGE_BUS_TYPE,
    },
    System::Ioctl::*,
};

const SMART_INTERVAL: Duration = Duration::from_secs(30);
const WINDOWS_INTERVAL: Duration = Duration::from_secs(5);
const ATA_PROPERTY_RETRY: Duration = Duration::from_secs(300);

#[derive(Clone, Copy, PartialEq)]
enum Transport {
    Ata,
    Nvme { local_controller: bool },
    Usb,
    Scsi,
    Other,
}
impl Transport {
    fn identify(bus: STORAGE_BUS_TYPE, interface: &Interface) -> Self {
        match interface {
            Interface::Usb(..) => Self::Usb,
            Interface::Nvme(node, _) => Self::Nvme {
                local_controller: node.is_some(),
            },
            Interface::Other if [BusTypeAta, BusTypeSata].contains(&bus) => Self::Ata,
            Interface::Other if [BusTypeSas, BusTypeScsi, BusTypeRAID].contains(&bus) => Self::Scsi,
            Interface::Other => Self::Other,
        }
    }
    fn health(self, dev: &Device, model: &str) -> Option<Smart> {
        let prediction = |ata: bool| {
            let mut buf = [0; size_of::<STORAGE_PREDICT_FAILURE>()];
            let data = dev.query(IOCTL_STORAGE_PREDICT_FAILURE, 0, &mut buf)?;
            (if ata { smart::ata(data, model) } else { None }).or_else(|| smart::prediction(data))
        };
        match self {
            Self::Ata => prediction(true),
            Self::Nvme { local_controller } => smart::nvme(dev, local_controller),
            Self::Usb => smart::nvme(dev, false).or_else(|| prediction(true)),
            Self::Scsi => prediction(false),
            Self::Other => None,
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct Measurement {
    smart: Option<Arc<Smart>>,
    smart_at: Option<Instant>,
    adapter: DiskTemperatures,
    note: Option<&'static str>,
    sampled: Option<Instant>,
    windows: DiskTemperatures,
    interval: Duration,
    retry_property: Option<Instant>,
}
impl Measurement {
    pub fn describe(&self, d: &mut Diagnostics, now: Instant) {
        let age = |at| now.saturating_duration_since(at);
        let mut readings = if self.sampled.is_some_and(|t| age(t) <= self.interval * 2) {
            self.windows.clone()
        } else {
            DiskTemperatures::new()
        };
        if let Some(s) = &self.smart
            && age(s.sampled) <= SMART_INTERVAL * 2
        {
            temperature::fill_missing(&mut readings, &s.temperatures);
        }
        if self.smart_at.is_some_and(|t| age(t) <= SMART_INTERVAL * 2) {
            temperature::fill_missing(&mut readings, &self.adapter);
        }
        d.disk_temperatures = readings;
        d.smart = self
            .smart
            .as_ref()
            .filter(|s| age(s.sampled) <= SMART_INTERVAL * 3)
            .cloned();
        d.smart_note = if self.smart_at.is_some_and(|t| age(t) > SMART_INTERVAL * 3)
            || self.smart.is_some() && d.smart.is_none()
        {
            Some("Диск не подтвердил новый замер.")
        } else {
            self.note
        };
    }

    pub fn sample(
        &mut self,
        dev: &Device,
        bus: STORAGE_BUS_TYPE,
        interface: &Interface,
        model: &str,
    ) {
        let path = Transport::identify(bus, interface);
        self.refresh(
            path,
            dev.is_asleep(),
            || path.health(dev, model),
            |id| {
                let mut buf = [0; 4096];
                let source = if id == StorageAdapterTemperatureProperty {
                    "Windows Storage · адаптер NVMe"
                } else {
                    "Windows Storage · диск"
                };
                property(dev, id, &mut buf)
                    .and_then(|b| temperature::windows(b, source))
                    .unwrap_or_default()
            },
        );
    }

    fn refresh(
        &mut self,
        path: Transport,
        asleep: bool,
        health: impl FnOnce() -> Option<Smart>,
        mut read: impl FnMut(STORAGE_PROPERTY_ID) -> DiskTemperatures,
    ) {
        if asleep {
            *self = Self {
                note: Some("Диск спит. Данные будут прочитаны после пробуждения."),
                ..Self::default()
            };
            return;
        }
        if self.smart_at.is_none_or(|t| t.elapsed() >= SMART_INTERVAL) {
            self.smart = health().map(Arc::new);
            self.note = self.smart.is_none().then_some(if path == Transport::Usb {
                "USB-мост не предоставляет нативный журнал NVMe / ATA через этот интерфейс Windows."
            } else {
                "Драйвер не вернул доступный журнал SMART."
            });
            // The adapter may expose additional indices. Never query a shared USB/RAID
            // adapter for the temperature of an individual disk behind it.
            self.adapter = if matches!(
                path,
                Transport::Nvme {
                    local_controller: true
                }
            ) {
                read(StorageAdapterTemperatureProperty)
            } else {
                DiskTemperatures::new()
            };
            self.smart_at = Some(Instant::now());
        }
        if self.sampled.is_some_and(|t| t.elapsed() < self.interval) {
            return;
        }
        // A good C2 does not imply the disk has no other sensors. Probe the device
        // property on ATA too, but don't keep hitting a driver's long unsupported-I/O timeout.
        let have_ata_temp = path == Transport::Ata
            && self
                .smart
                .as_ref()
                .is_some_and(|s| !s.temperatures.is_empty());
        if !have_ata_temp || self.retry_property.is_none_or(|t| Instant::now() >= t) {
            self.windows = read(StorageDeviceTemperatureProperty);
            self.retry_property = (have_ata_temp && self.windows.is_empty())
                .then(|| Instant::now() + ATA_PROPERTY_RETRY);
        }
        self.sampled = Some(Instant::now());
        self.interval = if path == Transport::Ata || self.windows.is_empty() {
            SMART_INTERVAL
        } else {
            WINDOWS_INTERVAL
        };
    }
}

#[cfg(test)]
mod tests;
