use super::{Entry, Source};
use quick_xml::{
    Reader, XmlVersion,
    events::{BytesStart, Event},
};
use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};
use winreg::{RegKey, enums::HKEY_CURRENT_USER};

const MODEL: &str =
    r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel";

#[derive(Clone)]
struct Task {
    id: String,
    name: String,
    exe: String,
    enabled: bool,
    publisher: String,
}

fn attribute(tag: &BytesStart<'_>, key: &[u8], reader: &Reader<&[u8]>) -> Option<String> {
    let attr = tag
        .attributes()
        .flatten()
        .find(|attr| attr.key.as_ref() == key)?;
    attr.decoded_and_normalized_value(XmlVersion::Implicit1_0, reader.decoder())
        .ok()
        .map(|s| s.into_owned())
}

fn tasks(manifest: &str) -> Vec<Task> {
    let mut reader = Reader::from_str(manifest);
    reader.config_mut().expand_empty_elements = true;
    let mut app_exe = String::new();
    let mut ext_exe = None;
    let mut tasks = Vec::new();
    let mut publisher = String::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(tag)) => match tag.local_name().as_ref() {
                b"PublisherDisplayName" => {
                    if let Ok(value) = reader.read_text(tag.name())
                        && let Ok(decoded) = value.decode()
                        && let Ok(name) = quick_xml::escape::unescape(&decoded)
                        && !name.starts_with("ms-resource:")
                    {
                        publisher = name.into_owned();
                    }
                }
                b"Application" => {
                    app_exe = attribute(&tag, b"Executable", &reader).unwrap_or_default()
                }
                b"Extension"
                    if attribute(&tag, b"Category", &reader).as_deref()
                        == Some("windows.startupTask") =>
                {
                    ext_exe = Some(
                        attribute(&tag, b"Executable", &reader).unwrap_or_else(|| app_exe.clone()),
                    );
                }
                b"StartupTask" if ext_exe.is_some() => {
                    if let Some(id) = attribute(&tag, b"TaskId", &reader)
                        .filter(|id| !id.is_empty() && !id.contains(['\\', '/']))
                    {
                        let name = attribute(&tag, b"DisplayName", &reader).unwrap_or_default();
                        let enabled = attribute(&tag, b"Enabled", &reader)
                            .is_some_and(|v| v.eq_ignore_ascii_case("true"));
                        tasks.push(Task {
                            id,
                            name,
                            exe: ext_exe.clone().unwrap_or_default(),
                            enabled,
                            publisher: String::new(),
                        });
                    }
                }
                _ => {}
            },
            Ok(Event::End(tag)) if tag.local_name().as_ref() == b"Extension" => ext_exe = None,
            Ok(Event::End(tag)) if tag.local_name().as_ref() == b"Application" => app_exe.clear(),
            Ok(Event::Eof) => break,
            Err(_) => return Vec::new(),
            _ => {}
        }
    }
    for task in &mut tasks {
        task.publisher.clone_from(&publisher);
    }
    tasks
}

static MANIFESTS: OnceLock<Mutex<HashMap<PathBuf, Vec<Task>>>> = OnceLock::new();
pub(super) fn append(rows: &mut Vec<Entry>) -> io::Result<()> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let repository = hkcu.open_subkey(format!(r"{MODEL}\Repository\Packages"))?;
    let states = hkcu.open_subkey(format!(r"{MODEL}\SystemAppData"));
    let mut cache = MANIFESTS
        .get_or_init(Mutex::default)
        .lock()
        .map_err(|_| io::Error::other("Недоступен кэш манифестов."))?;
    let mut seen = HashSet::new();
    let mut paths = HashSet::new();
    for full in repository.enum_keys().flatten() {
        let Some((product, _)) = full.split_once('_') else {
            continue;
        };
        let Some((_, publisher)) = full.rsplit_once('_') else {
            continue;
        };
        let family = format!("{product}_{publisher}");
        let Ok(package) = repository.open_subkey(&full) else {
            continue;
        };
        let Ok(root) = package.get_value::<String, _>("PackageRootFolder") else {
            continue;
        };
        let manifest = Path::new(&root).join("AppxManifest.xml");
        paths.insert(manifest.clone());
        let declarations = cache.entry(manifest.clone()).or_insert_with(|| {
            fs::read_to_string(manifest)
                .map(|v| tasks(&v))
                .unwrap_or_default()
        });
        for task in declarations.iter() {
            let reg_path = format!(r"{family}\{}", task.id);
            if !seen.insert(reg_path.clone()) {
                continue;
            }
            let state = states.as_ref().map_err(|e| e.kind()).and_then(|s| {
                s.open_subkey(&reg_path)
                    .and_then(|key| key.get_value::<u32, _>("State"))
                    .map_err(|e| e.kind())
            });
            let policy = matches!(state, Ok(3 | 4));
            let enabled = match state {
                Ok(0 | 1 | 3) => Some(false),
                Ok(2 | 4) => Some(true),
                Err(io::ErrorKind::NotFound) => Some(task.enabled),
                _ => None,
            };
            let name = if task.name.is_empty() || task.name.starts_with("ms-resource:") {
                format!("{product} · {}", task.id)
            } else {
                task.name.clone()
            };
            let command = if task.exe.is_empty() {
                format!("{family} · {}", task.id)
            } else {
                Path::new(&root).join(&task.exe).display().to_string()
            };
            rows.push(Entry {
                source: Source::Packaged,
                publisher: task.publisher.clone(),
                impact: None,
                key: reg_path.into(),
                name,
                command,
                enabled,
                disabled_at: None,
                target: Default::default(),
                policy,
                stamp: None,
            });
        }
    }
    cache.retain(|path, _| paths.contains(path));
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_only_startup_extensions_with_application_or_extension_executable() {
        let manifest = r#"<Package><Application Executable="app.exe"><Extension Category="windows.startupTask"><x:StartupTask TaskId="a" Enabled="true" DisplayName="A &amp; B"/></Extension><Extension Category="other"><x:StartupTask TaskId="ignore"/></Extension><Extension Category="windows.startupTask" Executable="task.exe"><x:StartupTask TaskId="b"/></Extension></Application></Package>"#;
        let tasks = super::tasks(manifest);
        assert_eq!(tasks.len(), 2);
        assert_eq!(
            (&tasks[0].name, &tasks[0].exe, tasks[0].enabled),
            (&"A & B".to_string(), &"app.exe".to_string(), true)
        );
        assert_eq!(tasks[1].exe, "task.exe");
    }
}
