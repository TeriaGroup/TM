use super::{Resource, pnp::Node};
use windows_sys::Win32::NetworkManagement::WiFi::{
    DEVPKEY_PciDevice_CurrentLinkSpeed, DEVPKEY_PciDevice_CurrentLinkWidth,
    DEVPKEY_PciDevice_MaxLinkSpeed, DEVPKEY_PciDevice_MaxLinkWidth,
};

#[derive(Clone, Default)]
struct Mode {
    generation: Option<u32>,
    lanes: Option<u32>,
}
impl Mode {
    fn new(speed: Option<u32>, width: Option<u32>) -> Self {
        Self {
            generation: speed.filter(|g| (1..=7).contains(g)),
            lanes: width.filter(|w| matches!(w, 1 | 2 | 4 | 8 | 12 | 16 | 32)),
        }
    }
    fn label(&self) -> Option<String> {
        match (self.generation, self.lanes) {
            (Some(g), Some(w)) => Some(format!("PCIe {g}.0 x{w}")),
            (Some(g), None) => Some(format!("PCIe {g}.0")),
            (None, Some(w)) => Some(format!("PCIe x{w}")),
            (None, None) => None,
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct Pcie {
    current: Mode,
    maximum: Mode,
}
impl Pcie {
    pub fn read(node: Node) -> Self {
        Self {
            current: Mode::new(
                node.number(&DEVPKEY_PciDevice_CurrentLinkSpeed),
                node.number(&DEVPKEY_PciDevice_CurrentLinkWidth),
            ),
            maximum: Mode::new(
                node.number(&DEVPKEY_PciDevice_MaxLinkSpeed),
                node.number(&DEVPKEY_PciDevice_MaxLinkWidth),
            ),
        }
    }
    pub fn describe(&self, r: &mut Resource) {
        r.add(
            "Подключение PCIe",
            self.current.label().as_deref().unwrap_or("—"),
        );
        if let Some(g) = self.current.generation {
            let rate = ["2,5", "5", "8", "16", "32", "64", "128"][g as usize - 1];
            r.add(
                "Скорость на линию",
                crate::i18n::localize_units(format!("{rate} ГТ/с")),
            );
        }
        if let Some(max) = self.maximum.label() {
            r.add("Максимум устройства", max);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::performance::Kind;

    #[test]
    fn negotiated_link_never_borrows_lanes_or_speed_from_maximum() {
        let maximum = Mode::new(Some(5), Some(16));
        let mut r = Resource::new("gpu", "GPU", "", Kind::Gpu);
        Pcie {
            current: Mode::new(Some(3), Some(8)),
            maximum,
        }
        .describe(&mut r);
        assert_eq!(r.details[0].1, "PCIe 3.0 x8");
        assert_eq!(r.details[1].1, "8 ГТ/с");
        assert_eq!(r.details[2].1, "PCIe 5.0 x16");
        assert_eq!(
            Mode::new(Some(0), Some(4)).label().as_deref(),
            Some("PCIe x4")
        );
        assert!(Mode::new(Some(255), Some(255)).label().is_none());
    }
}
