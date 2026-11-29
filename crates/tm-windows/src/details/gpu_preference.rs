//! Windows per-user graphics preference. It belongs to an application, not a PID or a live D3D context.
mod app;
mod registry;
use std::{fmt, io};
use tm_core::ProcessKey;
use winreg::{
    RegKey,
    enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, KEY_WOW64_64KEY},
};

const SETTINGS: &str = r"Software\Microsoft\DirectX\UserGpuPreferences";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AdapterId(u16, u16, u32);
impl AdapterId {
    fn from_pci([v, d, s]: [u32; 3]) -> Option<Self> {
        if v == 0 || d == 0 {
            return None;
        }
        Some(Self(v.try_into().ok()?, d.try_into().ok()?, s))
    }
    pub fn parse(s: &str) -> Option<Self> {
        let mut parts = s.split('&');
        let (v, d, sub) = (parts.next()?, parts.next()?, parts.next()?);
        if parts.next().is_some()
            || [v.len(), d.len(), sub.len()] != [4, 4, 8]
            || ![v, d, sub]
                .iter()
                .all(|s| s.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return None;
        }
        Self::from_pci([
            u32::from_str_radix(v, 16).ok()?,
            u32::from_str_radix(d, 16).ok()?,
            u32::from_str_radix(sub, 16).ok()?,
        ])
    }
}
impl fmt::Display for AdapterId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04X}&{:04X}&{:08X}", self.0, self.1, self.2)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Preference {
    System,
    PowerSaving,
    HighPerformance,
    Specific(AdapterId),
    Other(Vec<String>),
}
#[derive(Clone, Debug)]
pub struct Card {
    pub index: usize,
    pub name: String,
    pub id: AdapterId,
}
#[derive(Clone, Debug)]
pub struct Profile {
    pub process: ProcessKey,
    pub application: String,
    pub current: Preference,
    pub cards: Vec<Card>,
    pub specific_supported: bool,
}
impl Profile {
    pub fn unique_card(&self, id: AdapterId) -> Option<&Card> {
        let mut matches = self.cards.iter().filter(|c| c.id == id);
        let card = matches.next()?;
        matches.next().is_none().then_some(card)
    }
    pub fn can_select(&self, id: AdapterId) -> bool {
        self.specific_supported && self.cards.len() >= 2 && self.unique_card(id).is_some()
    }
}

fn inventory() -> (bool, Vec<Card>) {
    let build = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(
            r"SOFTWARE\Microsoft\Windows NT\CurrentVersion",
            KEY_QUERY_VALUE | KEY_WOW64_64KEY,
        )
        .and_then(|k| k.get_value::<String, _>("CurrentBuildNumber"));
    let supported = build
        .ok()
        .and_then(|s| s.parse::<u32>().ok())
        .is_some_and(|b| b >= 22000);
    let cards = crate::performance::render_adapters()
        .into_iter()
        .filter_map(|(index, name, pci)| {
            Some(Card {
                index,
                name,
                id: AdapterId::from_pci(pci)?,
            })
        })
        .collect();
    (supported, cards)
}

pub fn inspect(process: ProcessKey) -> io::Result<Profile> {
    let (_handle, application) = app::identity(process)?;
    let current = registry::read(&RegKey::predef(HKEY_CURRENT_USER), SETTINGS, &application)?;
    let (specific_supported, cards) = inventory();
    Ok(Profile {
        process,
        application,
        current,
        cards,
        specific_supported,
    })
}
pub fn apply(before: &Profile, next: Preference) -> io::Result<Profile> {
    let (supported, cards) = inventory();
    let (_handle, application) = app::identity(before.process)?;
    if application != before.application {
        return Err(io::Error::other(
            "Выбранное приложение изменилось. Обновите список.",
        ));
    }
    let mut live = Profile {
        process: before.process,
        application,
        current: before.current.clone(),
        cards,
        specific_supported: supported,
    };
    let card = match next {
        Preference::System => None,
        Preference::Specific(id) if live.can_select(id) => Some(id),
        _ => {
            return Err(io::Error::other(
                "Выбранная видеокарта сейчас недоступна для отдельного назначения. Обновите список.",
            ));
        }
    };
    live.current = registry::change(
        &RegKey::predef(HKEY_CURRENT_USER),
        SETTINGS,
        &live.application,
        &before.current,
        card,
    )?;
    Ok(live)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recycled_process_and_ambiguous_or_removed_adapter_cannot_be_targeted() {
        let process = ProcessKey {
            pid: std::process::id(),
            created_at: Some(1),
        };
        assert!(inspect(process).is_err());
        let id = AdapterId(0x1002, 0x13c0, 0x170c1565);
        let other = AdapterId(0x10de, 0x2c02, 0x53101462);
        let card = |index, id| Card {
            index,
            id,
            name: "Same reported name".into(),
        };
        let mut p = Profile {
            process,
            application: String::new(),
            current: Preference::System,
            specific_supported: true,
            cards: vec![card(0, id)],
        };
        assert!(!p.can_select(id));
        p.cards.push(card(1, other));
        assert!(p.can_select(id) && p.can_select(other));
        p.cards.swap(0, 1);
        assert_eq!(p.unique_card(id).unwrap().index, 0);
        p.cards.push(card(2, id));
        assert!(!p.can_select(id) && p.can_select(other));
        p.cards.retain(|c| c.id != other);
        assert!(!p.can_select(other));
        p.cards.push(card(3, other));
        p.specific_supported = false;
        assert!(!p.can_select(other));
    }
}
