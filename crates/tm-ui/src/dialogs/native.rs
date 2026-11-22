use std::{io, mem::size_of, path::Path, ptr::null_mut};
use windows_sys::{
    Win32::{
        Foundation::HWND,
        System::{Environment::ExpandEnvironmentStringsW, SystemInformation::GetSystemDirectoryW},
        UI::Controls::Dialogs::*,
    },
    core::w,
};

pub(super) fn browse(owner: isize) -> io::Result<Option<String>> {
    Ok(pick(owner, false)?.map(|p| format!("\"{}\"", p.display())))
}
pub(crate) fn pick_cpuz(owner: isize) -> io::Result<Option<std::path::PathBuf>> {
    pick(owner, true)
}
fn pick(owner: isize, report: bool) -> io::Result<Option<std::path::PathBuf>> {
    use std::os::windows::ffi::OsStringExt;
    let mut buffer = vec![0u16; 32768];
    let mut info = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner as HWND,
        lpstrFilter: if report {
            w!("Текстовый отчёт CPU-Z\0*.txt\0Все файлы\0*.*\0")
        } else {
            w!("Программы\0*.exe;*.com;*.cmd;*.bat\0Все файлы\0*.*\0")
        },
        lpstrTitle: if report {
            w!("Открыть отчёт CPU-Z")
        } else {
            w!("Выбор программы")
        },
        lpstrFile: buffer.as_mut_ptr(),
        nMaxFile: buffer.len() as u32,
        nFilterIndex: 1,
        Flags: OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    if unsafe { GetOpenFileNameW(&mut info) } == 0 {
        let error = unsafe { CommDlgExtendedError() };
        return if error == 0 {
            Ok(None)
        } else {
            Err(io::Error::other(format!("Диалог выбора файла: {error:#x}")))
        };
    }
    let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    Ok(Some(std::ffi::OsString::from_wide(&buffer[..end]).into()))
}

fn env_expand(input: &str) -> io::Result<String> {
    if !input.contains('%') {
        return Ok(input.to_owned());
    }
    let input: Vec<_> = input.encode_utf16().chain(Some(0)).collect();
    let mut needed = unsafe { ExpandEnvironmentStringsW(input.as_ptr(), null_mut(), 0) };
    while needed != 0 {
        let mut out = vec![0u16; needed as usize];
        let written =
            unsafe { ExpandEnvironmentStringsW(input.as_ptr(), out.as_mut_ptr(), needed) };
        if written > 0 && written <= needed {
            return Ok(String::from_utf16_lossy(&out[..written as usize - 1]));
        }
        needed = written;
    }
    Err(io::Error::last_os_error())
}

pub(super) fn parse_command(input: &str) -> io::Result<(String, String)> {
    let invalid = |message| io::Error::new(io::ErrorKind::InvalidInput, message);
    let input = input.trim();
    if input.is_empty() || input.contains('\0') {
        return Err(invalid("Введите имя программы или путь к файлу."));
    }
    let expanded = env_expand(input)?;
    let input = expanded.trim();
    if let Some(quoted) = input.strip_prefix('"') {
        let (file, rest) = quoted
            .split_once('"')
            .ok_or_else(|| invalid("Закройте кавычки после пути к программе."))?;
        if file.is_empty() || (!rest.is_empty() && !rest.starts_with(char::is_whitespace)) {
            return Err(invalid("Отделите аргументы от пути пробелом."));
        }
        return Ok((file.to_owned(), rest.trim_start().to_owned()));
    }
    // Resolve an unquoted absolute program path before splitting arguments. Passing an
    // ambiguous prefix such as C:\Program to ShellExecute could target another executable.
    if Path::new(input).is_absolute() {
        if Path::new(input).exists() {
            return Ok((input.to_owned(), String::new()));
        }
        for (offset, _) in input
            .char_indices()
            .rev()
            .filter(|(_, c)| c.is_whitespace())
        {
            let candidate = input[..offset].trim_end();
            if Path::new(candidate).is_file() {
                return Ok((
                    candidate.to_owned(),
                    input[offset..].trim_start().to_owned(),
                ));
            }
        }
    }
    let (target, args) = input.split_once(char::is_whitespace).unwrap_or((input, ""));
    if !args.is_empty()
        && Path::new(target).is_absolute()
        && Path::new(target).extension().is_none()
    {
        return Err(invalid("Заключите путь к программе с пробелами в кавычки."));
    }
    Ok((target.to_owned(), args.trim_start().to_owned()))
}

pub(super) fn task_manager_path() -> io::Result<String> {
    let mut output = vec![0u16; 260];
    loop {
        let written = unsafe { GetSystemDirectoryW(output.as_mut_ptr(), output.len() as u32) };
        if written == 0 {
            return Err(io::Error::last_os_error());
        }
        if (written as usize) < output.len() {
            return Ok(format!(
                "{}\\Taskmgr.exe",
                String::from_utf16_lossy(&output[..written as usize])
            ));
        }
        output.resize(written as usize + 1, 0);
    }
}

pub(super) fn search_url(name: &str) -> String {
    use std::fmt::Write;
    let mut url = "https://www.bing.com/search?q=".to_string();
    for &b in name.as_bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            url.push(char::from(b));
        } else {
            let _ = write!(&mut url, "%{b:02X}");
        }
    }
    url
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quoted_run_preserves_nested_arguments_and_trailing_backslashes() {
        assert_eq!(
            parse_command(r#""C:\Program Files\tool.exe"   /path "D:\data here\" /id:2"#).unwrap(),
            (
                r"C:\Program Files\tool.exe".into(),
                r#"/path "D:\data here\" /id:2"#.into()
            )
        );
        assert_eq!(
            parse_command("notepad.exe   example.txt").unwrap(),
            ("notepad.exe".into(), "example.txt".into())
        );
        assert!(parse_command(r#""C:\Program Files\tool.exe"#).is_err());
        assert!(parse_command("\"\" /args").is_err());
    }
    #[test]
    fn system_task_manager_path_is_absolute_and_publisher_text_is_url_encoded() {
        assert!(Path::new(&task_manager_path().unwrap()).is_absolute());
        assert_eq!(
            search_url("App + Б.exe"),
            "https://www.bing.com/search?q=App%20%2B%20%D0%91.exe"
        );
    }
}
