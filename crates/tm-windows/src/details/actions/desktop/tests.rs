use super::*;
use std::{
    fs,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    process::Command,
};
use windows_sys::Win32::{
    Foundation::WAIT_OBJECT_0,
    System::{
        Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
        Threading::{CreateEventW, OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
    },
};

#[test]
#[ignore = "requires a running interactive standard-user Explorer desktop and .NET Framework"]
fn live_desktop_starts_a_windowless_child_with_ordinary_rights_and_preserves_arguments() {
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("tm-shell-child-{pid}"));
    fs::create_dir(&dir).unwrap();
    let exe = dir.join("TM Desktop Probe.exe");
    let csc = PathBuf::from(std::env::var_os("WINDIR").unwrap())
        .join(r"Microsoft.NET\Framework64\v4.0.30319\csc.exe");
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join(r"tests\fixtures\DesktopChild.cs");
    let result = Command::new(csc)
        .args([
            "/nologo",
            "/codepage:65001",
            "/target:winexe",
            "/platform:x64",
        ])
        .arg(format!("/out:{}", exe.display()))
        .arg(source)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stdout)
    );
    let name = format!(r"Local\Dufa.TM.DesktopTest.{pid}");
    let wide: Vec<u16> = std::ffi::OsStr::new(&name)
        .encode_wide()
        .chain(Some(0))
        .collect();
    let event = unsafe { CreateEventW(ptr::null(), 0, 0, wide.as_ptr()) };
    assert!(!event.is_null());
    let event = unsafe { OwnedHandle::from_raw_handle(event) };
    assert!(unsafe { CoInitializeEx(ptr::null(), COINIT_APARTMENTTHREADED as u32) } >= 0);
    let launched = open(
        exe.to_str().unwrap(),
        &format!(r#""{name}" "тест с пробелом""#),
    );
    unsafe { CoUninitialize() };
    launched.unwrap();
    assert_eq!(
        unsafe { WaitForSingleObject(event.as_raw_handle(), 10_000) },
        WAIT_OBJECT_0
    );
    let observation = fs::read_to_string(dir.join("observed.txt")).unwrap();
    let (child, level) = observation.split_once('\n').unwrap();
    let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, child.parse().unwrap()) };
    if !handle.is_null() {
        let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
        assert_eq!(
            unsafe { WaitForSingleObject(handle.as_raw_handle(), 5_000) },
            WAIT_OBJECT_0
        );
    }
    fs::remove_dir_all(dir).unwrap();
    assert_eq!(level, "regular");
}
