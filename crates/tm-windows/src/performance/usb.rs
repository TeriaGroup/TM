use super::{
    Resource, Unit,
    pnp::{self, Device, Node, word},
};
use std::mem::offset_of;
use windows_sys::Win32::Devices::{Properties::DEVPKEY_Device_Address, Usb::*};

#[derive(Clone)]
pub(super) struct Port {
    hub: Vec<u16>,
    index: u32,
}
impl Port {
    pub fn for_device(node: Node) -> Option<Self> {
        let parent = node.parent()?.id()?;
        let hub = pnp::interfaces(&GUID_DEVINTERFACE_USB_HUB, Some(&parent))
            .into_iter()
            .next()?;
        let index = node
            .number(&DEVPKEY_Device_Address)
            .filter(|p| (1..=255).contains(p))?;
        Some(Self { hub, index })
    }

    pub fn read(&self) -> Option<Link> {
        let hub = Device::open(&self.hub)?;
        type Ex = USB_NODE_CONNECTION_INFORMATION_EX;
        // The trailing pipe list is variable length (USBView reserves up to 30 endpoints).
        let mut ex = [0u8; offset_of!(Ex, PipeList) + 30 * size_of::<USB_PIPE_INFO>()];
        ex[..4].copy_from_slice(&self.index.to_le_bytes());
        let n = ex.len();
        let data = hub.query(IOCTL_USB_GET_NODE_CONNECTION_INFORMATION_EX, n, &mut ex)?;
        if word(data, offset_of!(Ex, ConnectionStatus))? != DeviceConnected as u32
            || *data.get(offset_of!(Ex, DeviceIsHub))? != 0
        {
            return None;
        }
        let speed = i32::from(*data.get(offset_of!(Ex, Speed))?);
        let rev = offset_of!(Ex, DeviceDescriptor) + offset_of!(USB_DEVICE_DESCRIPTOR, bcdUSB);
        let revision = u16::from_le_bytes(*data.get(rev..)?.first_chunk()?);

        type V2 = USB_NODE_CONNECTION_INFORMATION_EX_V2;
        let n = size_of::<V2>();
        let mut v2 = [0u8; size_of::<V2>()];
        v2[..4].copy_from_slice(&self.index.to_le_bytes());
        v2[4..8].copy_from_slice(&(n as u32).to_le_bytes());
        v2[8..12].copy_from_slice(&4u32.to_le_bytes()); // USB_PROTOCOLS.Usb300
        let flags = hub
            .query(IOCTL_USB_GET_NODE_CONNECTION_INFORMATION_EX_V2, n, &mut v2)
            .and_then(|b| word(b, offset_of!(V2, Flags)));
        let mut link = Link::negotiated(speed, flags, revision)?;
        if let Link::Plus(rates) = &mut link {
            // Windows SDK usbioctl.h: USB_NODE_CONNECTION_SUPERSPEEDPLUS_INFORMATION,
            // not yet projected by windows-sys. All six fields are ULONG on both ABIs.
            const SSP: u32 = (FILE_DEVICE_USB << 16) | (289 << 2);
            let mut ssp = [0u8; 24];
            ssp[..4].copy_from_slice(&self.index.to_le_bytes());
            ssp[4..8].copy_from_slice(&24u32.to_le_bytes());
            *rates = hub.query(SSP, ssp.len(), &mut ssp).and_then(|b| {
                Some((
                    Lanes::decode(word(b, 8)?, word(b, 12)?)?,
                    Lanes::decode(word(b, 16)?, word(b, 20)?)?,
                ))
            });
        }
        Some(link)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Lanes {
    bps_per_lane: u64,
    count: u32,
}
impl Lanes {
    fn decode(attr: u32, extra_lanes: u32) -> Option<Self> {
        let mantissa = u64::from(attr >> 16);
        let exponent = (attr >> 4) & 3;
        if mantissa == 0 || extra_lanes > 15 {
            return None;
        }
        Some(Self {
            bps_per_lane: mantissa * 1000u64.pow(exponent),
            count: extra_lanes + 1,
        })
    }
    fn rate(self) -> String {
        Unit::BitsPerSecond.format(Some((self.bps_per_lane * u64::from(self.count)) as f64))
    }
    fn mode(self) -> &'static str {
        match (self.bps_per_lane, self.count) {
            (5_000_000_000, 2) => "USB 3.2 Gen 1x2",
            (10_000_000_000, 1) => "USB 3.2 Gen 2x1",
            (10_000_000_000, 2) => "USB 3.2 Gen 2x2",
            _ => "USB 3.x (SuperSpeedPlus)",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Link {
    Low,
    Full,
    High,
    Super,
    Plus(Option<(Lanes, Lanes)>),
}
impl Link {
    #[allow(non_upper_case_globals)] // SDK constants
    fn negotiated(speed: i32, flags: Option<u32>, revision: u16) -> Option<Self> {
        match (flags.unwrap_or(0), speed) {
            (f, _) if f & 4 != 0 => Some(Self::Plus(None)),
            (f, _) if f & 1 != 0 => Some(Self::Super),
            (_, UsbSuperSpeed) => Some(Self::Super),
            // EX alone can cap a real SuperSpeed link at HighSpeed. A 3.x descriptor
            // in that case is not evidence for *either* negotiated speed.
            (_, UsbHighSpeed) if flags.is_some() || revision < 0x0300 => Some(Self::High),
            (_, UsbFullSpeed) => Some(Self::Full),
            (_, UsbLowSpeed) => Some(Self::Low),
            _ => None,
        }
    }
    pub fn describe(link: Option<&Self>, r: &mut Resource) {
        let (mode, rate) = match link {
            Some(Self::Low) => ("USB 1.x (Low-Speed)", "1,5 Мбит/с".into()),
            Some(Self::Full) => ("USB 1.x (Full-Speed)", "12 Мбит/с".into()),
            Some(Self::High) => ("USB 2.0 (High-Speed)", "480 Мбит/с".into()),
            Some(Self::Super) => ("USB 3.0 (SuperSpeed)", "5 Гбит/с".into()),
            Some(Self::Plus(Some((rx, tx)))) if rx == tx => (rx.mode(), rx.rate()),
            Some(Self::Plus(Some((rx, tx)))) => (
                "USB 3.x (SuperSpeedPlus)",
                format!("приём {} · передача {}", rx.rate(), tx.rate()),
            ),
            Some(Self::Plus(None)) => ("USB 3.x (SuperSpeedPlus)", "Не менее 10 Гбит/с".into()),
            None => ("USB · режим неизвестен", "—".into()),
        };
        r.add("Режим USB", mode);
        r.add("Скорость соединения", rate);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_fast_flash_drive_on_a_usb2_port_is_still_high_speed() {
        // Bits 1 and 3 are capability, not operating mode.
        assert_eq!(
            Link::negotiated(UsbHighSpeed, Some(0b1010), 0x0210),
            Some(Link::High)
        );
        assert_eq!(
            Link::negotiated(UsbHighSpeed, Some(0b1011), 0x0310),
            Some(Link::Super)
        );
        assert_eq!(Link::negotiated(UsbHighSpeed, None, 0x0310), None);
        assert_eq!(
            Link::negotiated(UsbHighSpeed, Some(0b1111), 0x0320),
            Some(Link::Plus(None))
        );
    }
    #[test]
    fn superspeedplus_lane_count_and_exponent_determine_the_line_rate() {
        let gen2 = (10 << 16) | (3 << 4);
        let two_slow = Lanes::decode((5000 << 16) | (2 << 4), 1).unwrap();
        let one_fast = Lanes::decode(gen2, 0).unwrap();
        assert_eq!(two_slow.rate(), one_fast.rate());
        assert_eq!(two_slow.mode(), "USB 3.2 Gen 1x2");
        assert_eq!(one_fast.mode(), "USB 3.2 Gen 2x1");
        let two_fast = Lanes::decode(gen2, 1).unwrap();
        assert_eq!(two_fast.mode(), "USB 3.2 Gen 2x2");
        assert_eq!(two_fast.rate(), "20,0 Гбит/с");
        assert_eq!(Lanes::decode(0, 0), None);
    }
}
