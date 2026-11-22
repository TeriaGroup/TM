use super::{Resource, pnp::Node};
use windows_sys::Win32::Devices::Properties::*;
use winreg::{
    RegKey,
    enums::{HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_64KEY},
};

#[derive(Default)]
pub(super) struct Driver {
    provider: Option<String>,
    windows: Option<String>,
    release: Option<(&'static str, String)>,
    build: Option<String>,
    edition: Option<String>,
    date: Option<String>,
    inf: Option<String>,
}
impl Driver {
    pub fn read(node: Option<Node>, fallback: Option<&str>) -> Self {
        let text = |key| node.and_then(|n| n.text(key));
        let class = text(&DEVPKEY_Device_Driver).and_then(|s| display_class_key(&s));
        let read = |name: &str| {
            class
                .as_ref()?
                .get_value::<String, _>(name)
                .ok()
                .map(|s| s.trim().to_owned())
                .filter(|v| !v.is_empty())
        };
        let windows = text(&DEVPKEY_Device_DriverVersion)
            .or_else(|| read("DriverVersion"))
            .or_else(|| fallback.map(str::to_owned));
        let provider = text(&DEVPKEY_Device_DriverProvider).or_else(|| read("ProviderName"));
        let vendor = provider.as_deref().unwrap_or_default().to_ascii_lowercase();
        let mut release = None;
        let mut build = None;
        let mut edition = None;
        if vendor.contains("nvidia") {
            release = windows
                .as_deref()
                .and_then(nvidia_version)
                .map(|v| ("Драйвер NVIDIA", v));
        } else if vendor.contains("advanced micro devices")
            || vendor == "amd"
            || vendor.contains("ati technologies")
        {
            let (v, e) = amd_release(
                read("RadeonSoftwareVersion"),
                read("RadeonSoftwareEdition"),
                read("FireproSoftwareVersion"),
                read("FireproSoftwareEdition"),
            );
            release = v.map(|v| ("Драйвер AMD", v));
            edition = e;
            build = read("ReleaseVersion");
        }
        Self {
            provider,
            windows,
            release,
            build,
            edition,
            inf: text(&DEVPKEY_Device_DriverInfPath).or_else(|| read("InfPath")),
            date: node
                .and_then(|n| n.filetime(&DEVPKEY_Device_DriverDate))
                .and_then(|t| crate::format_file_time(t, false)),
        }
    }
    pub fn describe(&self, r: &mut Resource) {
        if let Some((label, v)) = &self.release {
            r.add(label, v);
        }
        for (label, value) in [
            ("Редакция AMD", &self.edition),
            ("Сборка AMD", &self.build),
            ("Поставщик драйвера", &self.provider),
            ("Версия драйвера Windows", &self.windows),
            ("Дата драйвера", &self.date),
            ("INF-файл", &self.inf),
        ] {
            if let Some(v) = value {
                r.add(label, v);
            }
        }
    }
}
fn amd_release(
    r: Option<String>,
    re: Option<String>,
    p: Option<String>,
    pe: Option<String>,
) -> (Option<String>, Option<String>) {
    match (r, p) {
        (Some(r), None) => (Some(r), re),
        (None, Some(p)) => (Some(p), pe),
        // Some drivers install metadata for both product lines on the same adapter.
        (Some(r), Some(p)) if r == p => (Some(r), re.filter(|e| Some(e) == pe.as_ref())),
        (Some(r), Some(p)) => (Some(format!("Radeon: {r} / PRO: {p}")), None),
        _ => (None, None),
    }
}
fn display_class_key(id: &str) -> Option<RegKey> {
    let (class, index) = id.split_once('\\')?;
    if !class.eq_ignore_ascii_case("{4d36e968-e325-11ce-bfc1-08002be10318}")
        || index.len() != 4
        || !index.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(
            format!(r"SYSTEM\CurrentControlSet\Control\Class\{id}"),
            KEY_READ | KEY_WOW64_64KEY,
        )
        .ok()
}
// NVIDIA Driver FAQ: last five digits of the Device Manager version, with a
// decimal point before the last two. The low word is zero-padded (e.g. 31.0.15.86).
fn nvidia_version(version: &str) -> Option<String> {
    let v = version
        .split('.')
        .map(str::parse::<u16>)
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    let [_, _, hi, lo] = v.as_slice() else {
        return None;
    };
    if *lo > 9999 {
        return None;
    }
    let code = u32::from(hi % 10) * 10_000 + u32::from(*lo);
    (code > 0).then(|| format!("{}.{:02}", code / 100, code % 100))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shared_amd_class_metadata_does_not_guess_active_edition() {
        let s = |x: &str| Some(x.to_owned());
        assert_eq!(
            amd_release(s("25.10.44"), s("Adrenalin"), s("25.10.44"), s("PRO")),
            (s("25.10.44"), None)
        );
        assert_eq!(
            amd_release(None, None, s("24.Q4"), s("PRO")),
            (s("24.Q4"), s("PRO"))
        );
        assert_eq!(amd_release(None, None, None, None), (None, None));
    }
    #[test]
    fn public_nvidia_version_preserves_leading_zeroes_and_rejects_invalid_input() {
        assert_eq!(nvidia_version("32.0.16.2124").as_deref(), Some("621.24"));
        assert_eq!(nvidia_version("31.0.15.86").as_deref(), Some("500.86"));
        assert_eq!(nvidia_version("621.24"), None);
        assert_eq!(nvidia_version("31.0.15.12345"), None);
    }
}
