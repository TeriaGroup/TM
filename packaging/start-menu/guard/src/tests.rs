use super::*;
use windows::Win32::UI::Shell::PropertiesSystem::PSCoerceToCanonicalValue;

#[test]
fn recognizes_only_the_unmodified_route_in_real_shell_links() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("Task Manager.lnk");
    let target = temp.path().join("TM.StartMenu.exe");
    let other = temp.path().join("other.exe");
    for exe in [&target, &other] {
        fs::write(exe, b"fixture, never executed").unwrap();
    }
    assert_eq!(inspect(&path, &target), Slot::Free);

    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
        for (dest, args, marked, result) in [
            (&target, "", true, Slot::Ours),
            (&other, "", true, Slot::Foreign),
            (&target, "changed", true, Slot::Foreign),
            (&target, "", false, Slot::Foreign),
        ] {
            let link: IShellLinkW =
                CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            link.SetPath(&HSTRING::from(dest.as_path())).unwrap();
            link.SetArguments(&HSTRING::from(args)).unwrap();
            if marked {
                let store: IPropertyStore = link.cast().unwrap();
                let mut id = APP_ID.into();
                PSCoerceToCanonicalValue(&PKEY_AppUserModel_ID, &mut id).unwrap();
                store.SetValue(&PKEY_AppUserModel_ID, &id).unwrap();
            }
            link.cast::<IPersistFile>()
                .unwrap()
                .Save(&HSTRING::from(path.as_path()), true)
                .unwrap();
            let before = fs::read(&path).unwrap();
            assert_eq!(inspect(&path, &target), result);
            assert_eq!(fs::read(&path).unwrap(), before);
        }
        CoUninitialize();
    }
}
