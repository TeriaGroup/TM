use super::*;
use eframe::egui::{self, RawInput, Theme, ViewportId};
use raw_window_handle::{HandleError, Win32WindowHandle, WindowHandle};
use std::ptr::null_mut;
use windows_sys::{
    Win32::{
        Foundation::{DWM_E_COMPOSITIONDISABLED, E_INVALIDARG, S_OK},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Input::KeyboardAndMouse::{GetActiveWindow, SetActiveWindow},
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

struct Hidden(HWND);
impl Hidden {
    fn new() -> Self {
        // WS_VISIBLE is intentionally absent: test native activation without displaying a
        // GUI, stealing the user's foreground, or talking to any existing application.
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                w!("STATIC"),
                w!("TM caption test"),
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                320,
                180,
                null_mut(),
                null_mut(),
                GetModuleHandleW(std::ptr::null()),
                null_mut(),
            )
        };
        assert!(!hwnd.is_null());
        Self(hwnd)
    }
    fn activate(&self) {
        unsafe {
            SetActiveWindow(self.0);
            assert_eq!(GetActiveWindow(), self.0);
            assert_eq!(IsWindowVisible(self.0), 0);
            assert_ne!(GetForegroundWindow(), self.0);
        }
    }
}
impl Drop for Hidden {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.0);
        }
    }
}
impl HasWindowHandle for Hidden {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let win = Win32WindowHandle::new(NonZeroIsize::new(self.0 as isize).unwrap());
        // This object owns the native window for the duration of the borrow.
        Ok(unsafe { WindowHandle::borrow_raw(RawWindowHandle::Win32(win)) })
    }
}
type Writes = Vec<(DWMWINDOWATTRIBUTE, u32)>;

fn frame(
    ctx: &Context,
    caption: &mut NativeCaption,
    window: &Hidden,
    system_theme: Theme,
    mut send: impl FnMut(HWND, DWMWINDOWATTRIBUTE, u32) -> i32,
) -> Writes {
    let focused = unsafe { GetActiveWindow() == window.0 };
    let mut input = RawInput {
        focused,
        system_theme: Some(system_theme),
        ..Default::default()
    };
    input.viewports.entry(ViewportId::ROOT).or_default().focused = Some(focused);
    let mut writes = Vec::new();
    let _ = ctx.run(input, |ctx| {
        caption.sync_with(window, ctx, |hw, a, c| {
            assert_eq!(hw, window.0);
            writes.push((a, c));
            send(hw, a, c)
        });
    });
    writes
}

#[test]
fn activating_the_native_window_keeps_the_title_bar_on_the_app_palette() {
    let main = Hidden::new();
    let other = Hidden::new();
    let supported = set_color(main.0, DWMWA_CAPTION_COLOR, DWMWA_COLOR_DEFAULT);
    if matches!(supported, E_INVALIDARG | DWM_E_COMPOSITIONDISABLED) {
        eprintln!("Custom caption colors are unsupported on this host ({supported:#x}).");
        return;
    }
    assert!(supported >= 0, "DWM probe: {supported:#x}");
    let ctx = Context::default();
    tm_fluent::SystemLook::default().install(&ctx);
    ctx.set_theme(egui::ThemePreference::System);
    let mut caption = NativeCaption::default();
    let mut sync = |root: &Hidden, theme| {
        frame(&ctx, &mut caption, root, theme, |hw, a, c| {
            let hr = set_color(hw, a, c);
            assert!(hr >= 0, "DWM rejected attribute {a} = {c:#08x}: {hr:#x}");
            hr
        })
    };
    for (theme, dark) in [(Theme::Dark, true), (Theme::Light, false)] {
        let p = Palette::new(dark);
        let rgb = |c: egui::Color32| u32::from_le_bytes([c.r(), c.g(), c.b(), 0]);
        for active in [true, false, true] {
            if active {
                main.activate();
            } else {
                other.activate();
            }
            let native = sync(&main, theme);
            let value = |attribute| {
                native
                    .iter()
                    .find(|(a, _)| *a == attribute)
                    .map(|(_, c)| *c)
            };
            // With the user's black colorization, inheriting the active caption is the bug.
            let observed = value(DWMWA_CAPTION_COLOR);
            assert_eq!(
                observed,
                Some(rgb(p.chrome)),
                "{theme:?} active={active}: requested native caption {observed:?}; inherited active accent would be black"
            );
            assert_eq!(
                value(DWMWA_TEXT_COLOR),
                Some(rgb(if active { p.ink } else { p.muted }))
            );
            assert_eq!(
                value(DWMWA_BORDER_COLOR),
                Some(rgb(if active { p.border } else { p.chrome }))
            );
            assert!(
                sync(&main, theme).is_empty(),
                "changing nothing must not repaint the native frame"
            );
            eprintln!(
                "{theme:?} active={active} caption={:#08x} text={:#08x} border={:#08x}; DWM S_OK",
                native[0].1, native[1].1, native[2].1
            );
        }
    }
}

#[test]
fn contrast_releases_all_colors_and_colorref_uses_windows_byte_order() {
    let mut p = Palette::new(true);
    p.chrome = egui::Color32::from_rgb(0x12, 0x34, 0x56);
    p.ink = egui::Color32::from_rgb(0xab, 0xcd, 0xef);
    assert_eq!(colors(p, true)[..2], [0x00563412, 0x00efcdab]);
    p.contrast = true;
    assert_eq!(colors(p, true), SYSTEM);
    assert_eq!(colors(p, false), SYSTEM);
}

#[test]
fn partial_rejection_releases_every_attribute_and_waits_for_a_real_change_before_retrying() {
    let ctx = Context::default();
    let first = Hidden::new();
    let second = Hidden::new();
    let mut caption = NativeCaption::default();
    let rejected = frame(&ctx, &mut caption, &first, Theme::Dark, |_, a, c| {
        if a == DWMWA_TEXT_COLOR && c != DWMWA_COLOR_DEFAULT {
            E_INVALIDARG
        } else {
            S_OK
        }
    });
    let resets = ATTRS.map(|a| (a, DWMWA_COLOR_DEFAULT));
    assert_eq!(rejected.len(), 5);
    assert!(rejected.ends_with(&resets));
    assert!(
        frame(&ctx, &mut caption, &first, Theme::Dark, |_, _, _| panic!(
            "cached failure"
        ))
        .is_empty()
    );
    caption.invalidate(); // A new Windows theme/compositor notification.
    assert_eq!(
        frame(&ctx, &mut caption, &first, Theme::Dark, |_, _, _| S_OK).len(),
        3
    );
    assert_eq!(
        frame(&ctx, &mut caption, &second, Theme::Dark, |_, _, _| S_OK).len(),
        3
    );
}
