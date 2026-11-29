use super::{AdapterId, Preference};
use std::io;
use winreg::{
    RegKey,
    enums::{KEY_QUERY_VALUE, KEY_SET_VALUE, KEY_WOW64_64KEY, REG_SZ},
    transaction::Transaction,
};
#[cfg(test)]
mod tests;

// Specific GPU from Windows Graphics Settings: VEN&DEV&SUBSYS, not a DXGI index, LUID or PCI revision.
const SPECIFIC: &str = "1073741824";
fn token(s: &str) -> Option<(bool, &str)> {
    let (key, value) = s.split_once('=')?;
    if key.trim().eq_ignore_ascii_case("GpuPreference") {
        Some((false, value.trim()))
    } else if key.trim().eq_ignore_ascii_case("SpecificAdapter") {
        Some((true, value.trim()))
    } else {
        None
    }
}
fn current(input: &str) -> Preference {
    let mut mode = None;
    let mut card = None;
    let mut duplicate = false;
    let mut parts = vec![];
    for s in input.split(';') {
        if let Some((adapter, v)) = token(s) {
            parts.push(s.to_owned());
            duplicate |= if adapter {
                card.replace(v).is_some()
            } else {
                mode.replace(v).is_some()
            };
        }
    }
    if !duplicate {
        match (mode, card) {
            (None | Some("0"), None) => return Preference::System,
            (Some("1"), _) => return Preference::PowerSaving,
            (Some("2"), _) => return Preference::HighPerformance,
            (Some(SPECIFIC), Some(value)) if let Some(id) = AdapterId::parse(value) => {
                return Preference::Specific(id);
            }
            _ => {}
        }
    }
    Preference::Other(parts)
}

fn updated(input: &str, card: Option<AdapterId>) -> Option<String> {
    let mut out: String = input
        .split_inclusive(';')
        .filter(|s| token(s.trim_end_matches(';')).is_none())
        .collect();
    if let Some(id) = card {
        if !out.is_empty() && !out.ends_with(';') {
            out.push(';');
        }
        use std::fmt::Write;
        write!(out, "SpecificAdapter={id};GpuPreference={SPECIFIC};").unwrap();
    }
    out.split(';').any(|s| !s.trim().is_empty()).then_some(out)
}
fn text(key: &RegKey, app: &str) -> io::Result<Option<String>> {
    let raw = match key.get_raw_value(app) {
        Ok(v) => v,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let invalid = || {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "Некорректная строка параметров графики Windows.",
        )
    };
    let (units, tail) = raw.bytes.as_chunks::<2>();
    if raw.vtype != REG_SZ || !tail.is_empty() {
        return Err(invalid());
    }
    let wide: Vec<_> = units.iter().map(|b| u16::from_le_bytes(*b)).collect();
    let data = wide.strip_suffix(&[0]).unwrap_or(&wide);
    if data.contains(&0) {
        return Err(invalid());
    }
    String::from_utf16(data).map(Some).map_err(|_| invalid())
}
pub(super) fn read(root: &RegKey, path: &str, app: &str) -> io::Result<Preference> {
    match root.open_subkey_with_flags(path, KEY_QUERY_VALUE | KEY_WOW64_64KEY) {
        Ok(k) => Ok(current(text(&k, app)?.as_deref().unwrap_or(""))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Preference::System),
        Err(e) => Err(e),
    }
}
pub(super) fn change(
    root: &RegKey,
    path: &str,
    app: &str,
    expected: &Preference,
    card: Option<AdapterId>,
) -> io::Result<Preference> {
    // An unrelated Settings change (e.g. HDR) is merged; another GPU selection is a conflict.
    let tx = Transaction::new()?;
    let (key, _) = root.create_subkey_transacted_with_flags(
        path,
        &tx,
        KEY_QUERY_VALUE | KEY_SET_VALUE | KEY_WOW64_64KEY,
    )?;
    let before = text(&key, app)?;
    let input = before.as_deref().unwrap_or("");
    if &current(input) != expected {
        return Err(io::Error::other(
            "Настройка GPU уже изменена. Нажмите «Обновить».",
        ));
    }
    let value = updated(input, card);
    let want = card.map_or(Preference::System, Preference::Specific);
    if value == before {
        return Ok(want);
    }
    match value {
        Some(s) => key.set_value(app, &s)?,
        None => key.delete_value(app)?,
    }
    drop(key);
    tx.commit()?;
    if read(root, path, app)? != want {
        return Err(io::Error::other(
            "Не удалось подтвердить сохранённое предпочтение GPU.",
        ));
    }
    Ok(want)
}
