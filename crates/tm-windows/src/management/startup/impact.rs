use super::Entry;
use quick_xml::{Reader, events::Event};
use std::{
    collections::HashMap,
    fs, io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::PathBuf,
    ptr,
};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::{
        Authorization::ConvertSidToStringSidW, GetTokenInformation, TOKEN_QUERY, TOKEN_USER,
        TokenUser,
    },
    System::Threading::{GetCurrentProcess, OpenProcessToken},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Impact {
    pub cpu_us: u64,
    pub disk_bytes: u64,
}
impl Impact {
    pub fn rank(self) -> u8 {
        if self.cpu_us > 1_000_000 || self.disk_bytes > 3 * 1024 * 1024 {
            2
        } else if self.cpu_us >= 300_000 || self.disk_bytes >= 300 * 1024 {
            1
        } else {
            0
        }
    }
    pub fn label(self) -> &'static str {
        ["Низкое", "Среднее", "Высокое"][usize::from(self.rank())]
    }
}

fn sid() -> Option<String> {
    let mut token = ptr::null_mut();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return None;
    }
    let token = unsafe { OwnedHandle::from_raw_handle(token) };
    let mut size = 0;
    unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            ptr::null_mut(),
            0,
            &mut size,
        );
    }
    if size == 0 {
        return None;
    }
    let mut buffer = vec![0usize; (size as usize).div_ceil(size_of::<usize>())];
    if unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            buffer.as_mut_ptr().cast(),
            size,
            &mut size,
        )
    } == 0
    {
        return None;
    }
    let mut text = ptr::null_mut();
    if unsafe {
        ConvertSidToStringSidW((*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid, &mut text)
    } == 0
    {
        return None;
    }
    let value = unsafe { crate::management::from_pcwstr(text) };
    unsafe {
        LocalFree(text.cast());
    }
    Some(value)
}

fn command_key(s: &str) -> String {
    let s = s.trim();
    s.strip_prefix('"')
        .and_then(|v| v.strip_suffix('"'))
        .filter(|s| !s.contains('"'))
        .unwrap_or(s)
        .to_lowercase()
}
fn read(xml: &str) -> HashMap<String, Impact> {
    let mut reader = Reader::from_str(xml);
    let mut result = HashMap::new();
    let (mut command, mut cpu, mut disk) = (String::new(), None, None);
    let mut inside = false;
    let mut field = "";
    loop {
        match reader.read_event() {
            Ok(Event::Start(tag)) => {
                if tag.local_name().as_ref() == b"Process" {
                    inside = true;
                    command.clear();
                    cpu = None;
                    disk = None;
                }
                if !inside {
                    continue;
                }
                let units = tag
                    .attributes()
                    .flatten()
                    .find(|v| v.key.as_ref() == b"Units")
                    .map(|a| a.value.into_owned());
                field = match (tag.local_name().as_ref(), units.as_deref()) {
                    (b"CommandLine", _) => "command",
                    (b"CpuUsage", Some(b"us")) => "cpu",
                    (b"DiskUsage", Some(b"bytes")) => "disk",
                    _ => "",
                };
            }
            Ok(Event::End(tag)) => {
                if tag.local_name().as_ref() == b"Process" {
                    if let (false, Some(c), Some(d)) = (command.trim().is_empty(), cpu, disk) {
                        let v = result.entry(command_key(&command)).or_insert(Impact {
                            cpu_us: 0,
                            disk_bytes: 0,
                        });
                        v.cpu_us = v.cpu_us.saturating_add(c);
                        v.disk_bytes = v.disk_bytes.saturating_add(d);
                    }
                    inside = false;
                }
                field = "";
            }
            Ok(Event::CData(value)) if field == "command" => {
                if let Ok(text) = value.decode() {
                    command.push_str(&text);
                }
            }
            Ok(Event::Text(value)) => {
                if let Ok(value) = value.decode() {
                    match field {
                        "cpu" => cpu = value.trim().parse::<u64>().ok(),
                        "disk" => disk = value.trim().parse::<u64>().ok(),
                        "command" => command.push_str(&value),
                        _ => {}
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => return HashMap::new(),
            _ => {}
        }
    }
    result
}

fn latest_report() -> io::Result<HashMap<String, Impact>> {
    let base = PathBuf::from(
        std::env::var_os("SystemRoot").ok_or_else(|| io::Error::other("SystemRoot"))?,
    )
    .join("System32/wdi/LogFiles/StartupInfo");
    let files = fs::read_dir(base)?;
    let prefix = format!(
        "{}_startupinfo",
        sid().ok_or_else(|| io::Error::other("SID"))?.to_lowercase()
    );
    let latest = files
        .flatten()
        .filter_map(|f| {
            let name = f.file_name().to_string_lossy().to_lowercase();
            let suffix = name.strip_prefix(&prefix)?.strip_suffix(".xml")?;
            if suffix.is_empty() || !suffix.bytes().all(|c| c.is_ascii_digit()) {
                return None;
            }
            Some((f.metadata().ok()?.modified().ok()?, f.path()))
        })
        .max_by_key(|(t, _)| *t);
    let Some((_, path)) = latest else {
        return Ok(HashMap::new());
    };
    let data = fs::read(path)?;
    let xml = if let Some(bytes) = data.strip_prefix(&[0xff, 0xfe]) {
        let (units, remainder) = bytes.as_chunks::<2>();
        if !remainder.is_empty() {
            return Err(io::Error::other("Неполный отчёт Windows."));
        }
        let chars = units
            .iter()
            .copied()
            .map(u16::from_le_bytes)
            .collect::<Vec<_>>();
        String::from_utf16(&chars).map_err(io::Error::other)?
    } else {
        String::from_utf8(data).map_err(io::Error::other)?
    };
    Ok(read(&xml))
}
pub(super) fn apply(rows: &mut [Entry]) {
    let Ok(usage) = latest_report() else {
        return;
    };
    let mut registrations = HashMap::<String, usize>::new();
    for item in rows.iter() {
        *registrations.entry(command_key(&item.command)).or_default() += 1;
    }
    for row in rows {
        let key = command_key(&row.command);
        if registrations.get(&key) == Some(&1) {
            row.impact = usage.get(&key).copied();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn classifies_only_measured_commands_with_known_units() {
        let xml = r#"<StartupInfo><Process><CommandLine><![CDATA["C:\Sample.exe"]]></CommandLine><DiskUsage Units="bytes">1200</DiskUsage><CpuUsage Units="us">302000</CpuUsage></Process><Process><CommandLine>x</CommandLine><CpuUsage Units="ms">2000</CpuUsage></Process></StartupInfo>"#;
        let measured = read(xml);
        assert_eq!(measured.len(), 1);
        assert_eq!(measured[r"c:\sample.exe"].label(), "Среднее");
    }
}
