//! The public startup API against a real Windows registry, without touching
//! the user's Run/StartupApproved keys. Predefined-key overrides are per process;
//! keep this case in its own integration-test executable.
use std::{
    ffi::OsString,
    fs,
    path::PathBuf,
    ptr,
    time::{SystemTime, UNIX_EPOCH},
};
use tm_windows::management::startup;
use windows_sys::Win32::System::Registry::RegOverridePredefKey;
use winreg::{RegKey, RegValue, enums::*};

struct Sandbox {
    software: RegKey,
    name: String,
    dir: PathBuf,
    old_appdata: Option<OsString>,
}
impl Drop for Sandbox {
    fn drop(&mut self) {
        unsafe {
            RegOverridePredefKey(HKEY_CURRENT_USER, ptr::null_mut());
            if let Some(old) = &self.old_appdata {
                std::env::set_var("LOCALAPPDATA", old);
            } else {
                std::env::remove_var("LOCALAPPDATA");
            }
        }
        let _ = self.software.delete_subkey_all(&self.name);
        let _ = fs::remove_dir_all(&self.dir);
    }
}
#[test]
fn public_api_toggles_removes_and_restores_exact_registration() {
    let name = format!(
        "TM-Startup-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let dir = std::env::temp_dir().join(&name);
    fs::create_dir(&dir).unwrap();
    let software = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags("Software", KEY_READ | KEY_WRITE)
        .unwrap();
    let (hive, disp) = software.create_subkey(&name).unwrap();
    assert_eq!(disp, REG_CREATED_NEW_KEY);
    let _guard = Sandbox {
        software,
        name: name.clone(),
        dir: dir.clone(),
        old_appdata: std::env::var_os("LOCALAPPDATA"),
    };
    assert_eq!(
        unsafe { RegOverridePredefKey(HKEY_CURRENT_USER, hive.raw_handle()) },
        0
    );
    unsafe {
        std::env::set_var("LOCALAPPDATA", &dir);
    }
    let (run, _) = hive
        .create_subkey(r"Software\Microsoft\Windows\CurrentVersion\Run")
        .unwrap();
    let bytes: Vec<_> = r#""%LOCALAPPDATA%\Клиент, Test\Update.exe" --processStart "Клиент.exe""#
        .encode_utf16()
        .chain(Some(0))
        .flat_map(u16::to_le_bytes)
        .collect();
    let raw = RegValue {
        vtype: REG_EXPAND_SZ,
        bytes: bytes.into(),
    };
    run.set_raw_value(&name, &raw).unwrap();
    let find = || {
        startup::inventory()
            .entries
            .into_iter()
            .find(|e| e.name == name && e.personal())
    };
    let e = find().expect("registration in overridden HKCU");
    assert!(e.removable() && e.enabled == Some(true));
    assert_eq!(
        e.target.file.as_deref(),
        Some(dir.join(r"Клиент, Test\Update.exe").to_str().unwrap())
    );
    startup::toggle(&e, false).unwrap();
    let off = find().unwrap();
    assert!(off.enabled == Some(false) && off.disabled_at.is_some());
    assert!(
        startup::toggle(&e, true).is_err(),
        "a stale row cannot undo an external change"
    );
    let approval = hive
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run")
        .unwrap();
    assert_eq!(approval.get_raw_value(&name).unwrap().bytes[0], 3);
    let saved = startup::remove(&off).unwrap();
    assert!(saved.backup.starts_with(&dir) && fs::metadata(&saved.backup).unwrap().len() > 100);
    assert!(find().is_none());
    run.set_value(&name, &"replacement").unwrap();
    assert!(startup::restore(&saved).is_err());
    assert_eq!(run.get_value::<String, _>(&name).unwrap(), "replacement");
    run.delete_value(&name).unwrap();
    startup::restore(&saved).unwrap();
    assert_eq!(run.get_raw_value(&name).unwrap(), raw);
    let restored = find().unwrap();
    assert_eq!(restored.enabled, Some(false));
    startup::toggle(&restored, true).unwrap();
    assert_eq!(
        approval.get_raw_value(&name).unwrap().bytes.as_ref(),
        &[2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
    );
    run.set_value(&name, &"changed command").unwrap();
    assert!(startup::toggle(&e, false).is_err());
}
