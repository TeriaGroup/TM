use std::{
    ffi::OsStr,
    io::{self, Write},
};

pub(super) fn run() -> Option<i32> {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(OsStr::new("--hotspot")) {
        return None;
    }
    // The GUI subsystem has no console when launched normally. Preserve explicitly piped handles.
    use windows_sys::Win32::{
        Foundation::INVALID_HANDLE_VALUE,
        System::Console::{ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_OUTPUT_HANDLE},
    };
    unsafe {
        let stdout = GetStdHandle(STD_OUTPUT_HANDLE);
        if stdout.is_null() || stdout == INVALID_HANDLE_VALUE {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
    const USAGE: &str =
        "task-manager.exe --hotspot [--json]\n0 — есть hotspot, 2 — нет измерений, 1 — ошибка.";
    let flag = args.next();
    if args.next().is_some() {
        let _ = writeln!(io::stderr(), "{USAGE}");
        return Some(1);
    }
    let json = match flag.as_deref() {
        None => false,
        Some(s) if s == "--json" => true,
        Some(s) if s == "--help" => {
            return Some(if writeln!(io::stdout(), "{USAGE}").is_ok() {
                0
            } else {
                1
            });
        }
        _ => {
            let _ = writeln!(io::stderr(), "{USAGE}");
            return Some(1);
        }
    };
    let report = tm_windows::performance::hotspot::check();
    let mut out = io::stdout().lock();
    let result = if json {
        serde_json::to_writer(&mut out, &report)
            .map_err(io::Error::other)
            .and_then(|()| writeln!(out))
    } else {
        writeln!(out, "{}", report.text())
    };
    Some(if result.and_then(|()| out.flush()).is_err() {
        1
    } else if report.has_measurement() {
        0
    } else {
        2
    })
}
