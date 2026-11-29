use super::*;
use std::time::{SystemTime, UNIX_EPOCH};
use winreg::{
    HKCU,
    enums::{REG_CREATED_NEW_KEY, REG_OPTION_VOLATILE},
};

struct TestKey(String);
impl Drop for TestKey {
    fn drop(&mut self) {
        let _ = HKCU.delete_subkey(&self.0);
    }
}
fn isolated() -> (TestKey, RegKey) {
    let tick = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = format!(r"Software\TM-GpuPref-Test-{}-{tick}", std::process::id());
    let (key, why) = HKCU
        .create_subkey_with_options_flags(
            &path,
            REG_OPTION_VOLATILE,
            KEY_SET_VALUE | KEY_QUERY_VALUE | KEY_WOW64_64KEY,
        )
        .unwrap();
    assert_eq!(why, REG_CREATED_NEW_KEY);
    (TestKey(path), key)
}
#[test]
fn exact_card_round_trips_per_path_preserving_hdr_and_concurrent_non_gpu_edits() {
    let (test, key) = isolated();
    let game = r"C:\Игры\A\client.exe";
    let other = r"C:\Игры\B\client.exe";
    let id = AdapterId::parse("10de&2c02&53101462").unwrap();
    key.set_value(game, &"GpuPreference=1;AutoHDREnable=0;")
        .unwrap();
    key.set_value(other, &"GpuPreference=2;").unwrap();
    let initial = read(HKCU, &test.0, game).unwrap();
    assert_eq!(initial, Preference::PowerSaving);
    key.set_value(game, &"GpuPreference=1;AutoHDREnable=1;FutureFlag=а б;")
        .unwrap();
    assert_eq!(
        change(HKCU, &test.0, game, &initial, Some(id)).unwrap(),
        Preference::Specific(id)
    );
    assert_eq!(
        key.get_value::<String, _>(game).unwrap(),
        "AutoHDREnable=1;FutureFlag=а б;SpecificAdapter=10DE&2C02&53101462;GpuPreference=1073741824;"
    );
    assert_eq!(
        change(HKCU, &test.0, game, &Preference::Specific(id), None).unwrap(),
        Preference::System
    );
    assert_eq!(
        key.get_value::<String, _>(game).unwrap(),
        "AutoHDREnable=1;FutureFlag=а б;"
    );
    assert_eq!(
        key.get_value::<String, _>(other).unwrap(),
        "GpuPreference=2;"
    );
    let app = "Test.Game_abc!Play";
    change(HKCU, &test.0, app, &Preference::System, Some(id)).unwrap();
    key.set_value(app, &"GpuPreference=1;").unwrap();
    assert!(change(HKCU, &test.0, app, &Preference::Specific(id), None).is_err());
    assert_eq!(key.get_value::<String, _>(app).unwrap(), "GpuPreference=1;");
    change(HKCU, &test.0, app, &Preference::PowerSaving, None).unwrap();
    assert_eq!(
        key.get_raw_value(app).unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
}
#[test]
fn unreadable_and_ambiguous_existing_policies_never_become_an_exact_card() {
    let (test, key) = isolated();
    let app = r"C:\Test\a.exe";
    key.set_value(app, &42u32).unwrap();
    assert!(read(HKCU, &test.0, app).is_err());
    assert!(change(HKCU, &test.0, app, &Preference::System, None).is_err());
    assert_eq!(key.get_value::<u32, _>(app).unwrap(), 42);
    for value in [
        "SpecificAdapter=10DE&2C02&53101462;",
        "GpuPreference=1073741824;",
        "GpuPreference=1073741824;SpecificAdapter=10DE&2C02&53101462&A1;",
        "GpuPreference=1;GpuPreference=2;",
        "GpuPreference=9;",
    ] {
        assert!(matches!(current(value), Preference::Other(_)), "{value}");
    }
    assert_eq!(
        current("SpecificAdapter=10DE&2C02&53101462;GpuPreference=2;"),
        Preference::HighPerformance
    );
}
