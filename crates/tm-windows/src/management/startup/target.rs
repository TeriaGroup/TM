use super::Source;
use std::{
    fs,
    path::{Component, Path},
};
use windows::{
    Win32::{
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, STGM_READ},
        UI::Shell::{IShellLinkW, SLGP_RAWPATH, ShellLink},
    },
    core::{Interface, PCWSTR},
};
use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};

pub(super) struct Com(bool);
impl Com {
    pub fn init() -> Self {
        Self(unsafe { CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) } >= 0)
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() }
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Target {
    pub file: Option<String>,
    pub present: Option<bool>,
    matcher: Option<Matcher>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
enum Matcher {
    Exact(String),
    Squirrel { base: String, exe: String },
}

fn expand(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some((head, tail)) = rest.split_once('%') {
        let Some((key, next)) = tail.split_once('%') else {
            break;
        };
        out.push_str(head);
        if let Ok(v) = std::env::var(key) {
            out.push_str(&v);
        } else {
            out.push('%');
            out.push_str(key);
            out.push('%');
        }
        rest = next;
    }
    out.push_str(rest);
    out
}
fn local_file(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() > 3
        && b[0].is_ascii_alphabetic()
        && b[1] == b':'
        && matches!(b[2], b'\\' | b'/')
        && !Path::new(s)
            .components()
            .any(|c| matches!(c, Component::ParentDir))
}
fn normalized(s: &str) -> String {
    s.strip_prefix(r"\\?\")
        .unwrap_or(s)
        .replace('/', "\\")
        .to_lowercase()
}
fn split_command(s: &str) -> Option<(&str, &str)> {
    let s = s.trim();
    if let Some(q) = s.strip_prefix('"') {
        let (p, a) = q.split_once('"')?;
        return Some((p, a.trim()));
    }
    let end = s.find(char::is_whitespace).unwrap_or(s.len());
    let first = &s[..end];
    if first.to_ascii_lowercase().ends_with(".exe") {
        return Some((first, s[end..].trim()));
    }
    // Never associate an ambiguous unquoted command with a different executable.
    let end = s
        .to_ascii_lowercase()
        .match_indices(".exe")
        .map(|(i, _)| i + 4)
        .find(|&i| s[i..].chars().next().is_none_or(char::is_whitespace))?;
    let path = &s[..end];
    if !local_file(path)
        || path
            .match_indices(char::is_whitespace)
            .any(|(i, _)| Path::new(&format!("{}.exe", &path[..i])).is_file())
    {
        return None;
    }
    Some((path, s[end..].trim()))
}
fn shortcut(path: &str) -> Option<(String, String)> {
    let wide: Vec<_> = path.encode_utf16().chain(Some(0)).collect();
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        link.cast::<IPersistFile>()
            .ok()?
            .Load(PCWSTR(wide.as_ptr()), STGM_READ)
            .ok()?;
        let mut dest = vec![0u16; 32768];
        link.GetPath(&mut dest, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)
            .ok()?;
        let mut args = vec![0u16; 32768];
        let _ = link.GetArguments(&mut args);
        let text = |v: &[u16]| {
            String::from_utf16_lossy(&v[..v.iter().position(|c| *c == 0).unwrap_or(v.len())])
        };
        Some((text(&dest), text(&args)))
    }
}
impl Target {
    pub(super) fn read(command: &str, source: Source) -> Self {
        let expanded = expand(command);
        let pair = match source {
            Source::UserFolder | Source::CommonFolder
                if Path::new(&expanded)
                    .extension()
                    .is_some_and(|v| v.eq_ignore_ascii_case("lnk")) =>
            {
                shortcut(&expanded)
            }
            Source::UserFolder | Source::CommonFolder | Source::Packaged => {
                Some((expanded.clone(), String::new()))
            }
            _ => split_command(&expanded).map(|(p, a)| (p.into(), a.into())),
        };
        let Some((path, args)) = pair else {
            return Self::default();
        };
        let path = expand(&path);
        if !local_file(&path) {
            return Self::default();
        }
        let present = match fs::metadata(&path) {
            Ok(m) => Some(m.is_file()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(false),
            _ => None,
        };
        Self {
            matcher: Matcher::for_command(&path, &args),
            file: Some(path),
            present,
        }
    }
    pub fn can_match_process(&self) -> bool {
        self.matcher.is_some()
    }
    pub fn matches_process(&self, path: &str) -> bool {
        self.matcher
            .as_ref()
            .is_some_and(|m| m.matches(&normalized(path)))
    }
}
impl Matcher {
    fn for_command(path: &str, args: &str) -> Option<Self> {
        let path = normalized(path);
        let (base, name) = path.rsplit_once('\\')?;
        if name == "update.exe" {
            let mut a = args.splitn(2, char::is_whitespace);
            if !a.next()?.eq_ignore_ascii_case("--processStart") {
                return None;
            }
            let rest = a.next()?.trim();
            let exe = if let Some(v) = rest.strip_prefix('"') {
                v.split_once('"')?.0
            } else {
                rest.split_ascii_whitespace().next()?
            };
            if exe.contains(['\\', '/', ':', '"']) || !exe.to_ascii_lowercase().ends_with(".exe") {
                return None;
            }
            return Some(Self::Squirrel {
                base: base.into(),
                exe: exe.to_lowercase(),
            });
        }
        if !name.ends_with(".exe")
            || matches!(
                name,
                "cmd.exe"
                    | "powershell.exe"
                    | "pwsh.exe"
                    | "rundll32.exe"
                    | "wscript.exe"
                    | "cscript.exe"
                    | "mshta.exe"
                    | "explorer.exe"
                    | "svchost.exe"
                    | "conhost.exe"
                    | "dllhost.exe"
                    | "msiexec.exe"
                    | "java.exe"
                    | "javaw.exe"
                    | "python.exe"
                    | "pythonw.exe"
                    | "node.exe"
            )
        {
            return None;
        }
        Some(Self::Exact(path))
    }
    fn matches(&self, p: &str) -> bool {
        match self {
            Self::Exact(file) => file == p,
            Self::Squirrel { base, exe } => {
                let Some(tail) = p.strip_prefix(base).and_then(|s| s.strip_prefix('\\')) else {
                    return false;
                };
                if tail == exe {
                    return true;
                }
                tail.split_once('\\').is_some_and(|(dir, name)| {
                    name == exe
                        && dir.strip_prefix("app-").is_some_and(|v| {
                            v.starts_with(|c: char| c.is_ascii_digit()) && !v.contains(['\\', '/'])
                        })
                })
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn real_shell_link_resolves_the_selected_executable_without_starting_it() {
        use std::{
            os::windows::ffi::OsStrExt,
            time::{SystemTime, UNIX_EPOCH},
        };
        let _com = Com::init();
        let exe = std::env::current_exe().unwrap();
        let path = std::env::temp_dir().join(format!(
            "TM тест {}, {}.lnk",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_file(&self.0);
            }
        }
        let _cleanup = Cleanup(path.clone());
        let wide = |p: &Path| {
            p.as_os_str()
                .encode_wide()
                .chain(Some(0))
                .collect::<Vec<u16>>()
        };
        unsafe {
            let link: IShellLinkW =
                CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            link.SetPath(PCWSTR(wide(&exe).as_ptr())).unwrap();
            link.cast::<IPersistFile>()
                .unwrap()
                .Save(PCWSTR(wide(&path).as_ptr()), true)
                .unwrap();
        }
        let target = Target::read(path.to_str().unwrap(), Source::UserFolder);
        assert_eq!(target.present, Some(true));
        assert!(target.matches_process(exe.to_str().unwrap()));
    }
    #[test]
    fn launcher_matches_only_the_app_in_this_installation() {
        let m = Matcher::for_command(
            r"C:\Apps\Faceit\Update.exe",
            r#"--processStart "FACEIT.exe""#,
        )
        .unwrap();
        assert!(m.matches(r"c:\apps\faceit\app-2.4.1\faceit.exe"));
        for p in [
            r"c:\elsewhere\faceit.exe",
            r"c:\apps\faceit\update.exe",
            r"c:\apps\faceit2\app-1\faceit.exe",
            r"c:\apps\faceit\app-1\x\faceit.exe",
        ] {
            assert!(!m.matches(p));
        }
        assert!(Matcher::for_command(r"C:\Windows\System32\rundll32.exe", "x").is_none());
    }
}
