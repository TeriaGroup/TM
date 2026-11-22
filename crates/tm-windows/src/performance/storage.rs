mod inventory;
mod sensors;
mod smart;
mod temperature;

use super::{
    Resource, Unit,
    pcie::Pcie,
    pnp::{Device, Node, word},
    usb, wide_text,
};
pub(super) use inventory::Inventory;
use std::{
    mem::offset_of,
    time::{Duration, Instant},
};
use windows_sys::Win32::{Storage::FileSystem::*, System::Ioctl::*};

fn disk_number(device: &Device) -> Option<u32> {
    let mut buf = [0u8; size_of::<STORAGE_DEVICE_NUMBER>()];
    let b = device.query(IOCTL_STORAGE_GET_DEVICE_NUMBER, 0, &mut buf)?;
    if word(b, offset_of!(STORAGE_DEVICE_NUMBER, DeviceType))? != FILE_DEVICE_DISK {
        return None;
    }
    word(b, offset_of!(STORAGE_DEVICE_NUMBER, DeviceNumber)).filter(|n| *n != u32::MAX)
}

fn property<'a>(device: &Device, id: STORAGE_PROPERTY_ID, buf: &'a mut [u8]) -> Option<&'a [u8]> {
    let query = buf.get_mut(..size_of::<STORAGE_PROPERTY_QUERY>())?;
    query.fill(0); // PropertyStandardQuery
    query[..4].copy_from_slice(&id.to_le_bytes());
    device.query(
        IOCTL_STORAGE_QUERY_PROPERTY,
        size_of::<STORAGE_PROPERTY_QUERY>(),
        buf,
    )
}

#[derive(Clone)]
enum Interface {
    Usb(Option<usb::Port>, Option<usb::Link>),
    Nvme(Option<Node>, Pcie),
    Other,
}
impl Interface {
    #[allow(non_upper_case_globals)] // Match the Windows SDK bus-type constants.
    fn label(&self, reported: STORAGE_BUS_TYPE) -> &'static str {
        // A UASP bridge, for example, can present a SCSI disk on a physical USB port.
        let bus = match self {
            Self::Usb(..) => BusTypeUsb,
            Self::Nvme(..) => BusTypeNvme,
            Self::Other => reported,
        };
        // BusTypeNvmeof in Windows SDK 26100 ntddstor.h; not named in windows-sys 0.61.
        const BUS_TYPE_NVME_OF: STORAGE_BUS_TYPE = 20;
        match bus {
            BusTypeSata => "SATA",
            BusTypeSas => "SAS",
            BusTypeUsb => "USB",
            BusTypeNvme => "NVMe",
            BusTypeAta => "ATA",
            BusTypeAtapi => "ATAPI",
            BusTypeScsi => "SCSI",
            BusTypeiScsi => "iSCSI",
            BusTypeRAID => "RAID",
            BusTypeFibre => "Fibre Channel",
            BusType1394 => "IEEE 1394 (FireWire)",
            BusTypeSsa => "SSA",
            BusTypeSd => "SD",
            BusTypeMmc => "MMC",
            BusTypeUfs => "UFS",
            BusTypeSCM => "SCM",
            BusTypeSpaces => "Дисковые пространства Windows",
            BusTypeVirtual => "Виртуальный",
            BusTypeFileBackedVirtual => "Виртуальный (файл)",
            BUS_TYPE_NVME_OF => "NVMe over Fabrics",
            _ => "—",
        }
    }

    fn identify(node: Option<Node>, bus: STORAGE_BUS_TYPE) -> Self {
        let mut next = node;
        for _ in 0..32 {
            let Some(node) = next else { break };
            let Some(id) = node.id() else { break };
            let id = wide_text(&id).to_ascii_uppercase();
            let mut parts = id.split('\\');
            match (parts.next(), parts.next()) {
                // Skip composite functions; the physical USB device owns the hub port.
                (Some("USB"), Some(hw)) if hw.starts_with("VID_") && !hw.contains("&MI_") => {
                    return Self::Usb(usb::Port::for_device(node), None);
                }
                (Some("USB"), Some(hw)) if hw.starts_with("ROOT_HUB") => {
                    return Self::Usb(None, None);
                }
                (Some("PCI"), _) => {
                    // Stop at the first PCI function; never report an upstream bridge's link.
                    if bus != BusTypeUsb && node.is_nvme_controller() {
                        return Self::Nvme(Some(node), Pcie::default());
                    }
                    break;
                }
                _ => {}
            }
            next = node.parent();
        }
        if bus == BusTypeUsb {
            Self::Usb(None, None)
        } else if bus == BusTypeNvme {
            Self::Nvme(None, Pcie::default())
        } else {
            Self::Other
        }
    }
}

#[derive(Clone)]
pub(super) struct Disk {
    pub index: u32,
    pub key: String,
    pub model: String,
    pub capacity: Option<u64>,
    kind: Option<&'static str>,
    bus: STORAGE_BUS_TYPE,
    interface: Interface,
    sensor: sensors::Measurement,
    identified: Instant,
    link_at: Instant,
}
impl Disk {
    fn probe(path: &[u16], cached: Option<Self>) -> Option<Self> {
        let device = Device::open(path)?;
        let index = disk_number(&device)?;
        let mut disk = match cached.filter(|old| old.index == index) {
            Some(old) if old.identified.elapsed() < Duration::from_secs(30) => old,
            previous => {
                let mut disk = Self::read(index, &device, path);
                if let Some(old) = previous.filter(|old| old.model == disk.model) {
                    disk.sensor = old.sensor;
                }
                disk
            }
        };
        disk.sample_link();
        disk.sensor
            .sample(&device, disk.bus, &disk.interface, &disk.model);
        Some(disk)
    }
    fn read(index: u32, device: &Device, path: &[u16]) -> Self {
        let mut buf = [0u8; 4096];
        let capacity = device
            .query(IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, 0, &mut buf)
            .and_then(|b| {
                b.get(offset_of!(DISK_GEOMETRY_EX, DiskSize)..)?
                    .first_chunk()
            })
            .map(|v| i64::from_le_bytes(*v))
            .and_then(|v| u64::try_from(v).ok())
            .filter(|v| *v != 0);
        let mut bus = BusTypeUnknown;
        let mut model = String::new();
        if let Some(data) = property(device, StorageDeviceProperty, &mut buf) {
            type Desc = STORAGE_DEVICE_DESCRIPTOR;
            if let Some(v) = word(data, offset_of!(Desc, BusType)) {
                bus = v as STORAGE_BUS_TYPE;
            }
            if let Some(start) = word(data, offset_of!(Desc, ProductIdOffset)).filter(|v| *v != 0)
                && let Some(text) = data.get(start as usize..)
            {
                model = String::from_utf8_lossy(text.split(|b| *b == 0).next().unwrap_or_default())
                    .trim()
                    .into();
            }
        }
        let interface = Interface::identify(Node::from_interface(path), bus);
        let kind = match interface {
            Interface::Usb(..) => Some("USB-накопитель"),
            Interface::Nvme(..) => Some("SSD (NVMe)"),
            Interface::Other => property(device, StorageDeviceSeekPenaltyProperty, &mut buf)
                .and_then(|b| {
                    b.get(offset_of!(
                        DEVICE_SEEK_PENALTY_DESCRIPTOR,
                        IncursSeekPenalty
                    ))
                })
                .map(|v| if *v != 0 { "HDD" } else { "SSD" }),
        };
        Self {
            index,
            key: format!("disk-{}", wide_text(path)),
            model,
            capacity,
            kind,
            bus,
            interface,
            sensor: sensors::Measurement::default(),
            identified: Instant::now(),
            link_at: Instant::now(),
        }
    }

    fn sample_link(&mut self) {
        match &mut self.interface {
            Interface::Usb(port, link) => *link = port.as_ref().and_then(usb::Port::read),
            Interface::Nvme(Some(node), link) => *link = Pcie::read(*node),
            _ => {}
        }
        self.link_at = Instant::now();
    }

    pub fn describe(&self, r: &mut Resource) {
        self.sensor.describe(&mut r.diagnostics, Instant::now());
        if let Some(cap) = self.capacity {
            r.add("Ёмкость", Unit::Bytes.format(Some(cap as f64)));
        }
        if let Some(kind) = self.kind {
            r.add("Тип", kind);
        }
        r.add("Интерфейс", self.interface.label(self.bus));
        let fresh = self.link_at.elapsed() <= Duration::from_secs(15);
        match &self.interface {
            Interface::Usb(..) if !fresh => usb::Link::describe(None, r),
            Interface::Nvme(..) if !fresh => Pcie::default().describe(r),
            Interface::Usb(_, link) => usb::Link::describe(link.as_ref(), r),
            Interface::Nvme(_, link) => link.describe(r),
            Interface::Other => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disk_details_distinguish_medium_transport_and_usb_bridge() {
        use crate::performance::Kind;
        let now = Instant::now();
        for (reported, interface, expected) in [
            (BusTypeSata, Interface::Other, "SATA"),
            (BusTypeSas, Interface::Other, "SAS"),
            (BusTypeScsi, Interface::Other, "SCSI"),
            (BusTypeRAID, Interface::Other, "RAID"),
            (BusTypeScsi, Interface::Usb(None, None), "USB"),
            (BusTypeUnknown, Interface::Other, "—"),
        ] {
            let disk = Disk {
                index: 0,
                key: "disk".into(),
                model: String::new(),
                capacity: None,
                kind: Some("HDD"),
                bus: reported,
                interface,
                sensor: Default::default(),
                identified: now,
                link_at: now,
            };
            let mut r = Resource::new("disk", "Диск", "", Kind::Disk);
            disk.describe(&mut r);
            assert!(r.details.windows(2).any(|rows| rows[0].0 == "Тип"
                && rows[0].1 == "HDD"
                && rows[1].0 == "Интерфейс"
                && rows[1].1 == expected));
        }
    }
}
