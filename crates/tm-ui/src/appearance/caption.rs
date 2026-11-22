//! The frame above the client area belongs to DWM, not to the egui painter.
use eframe::egui::{Color32, Context};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::num::NonZeroIsize;
use tm_fluent::Palette;
use windows_sys::Win32::{
    Foundation::HWND,
    Graphics::Dwm::{
        DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_COLOR_DEFAULT, DWMWA_TEXT_COLOR,
        DWMWINDOWATTRIBUTE, DwmSetWindowAttribute,
    },
};

const ATTRS: [DWMWINDOWATTRIBUTE; 3] = [DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_BORDER_COLOR];
const SYSTEM: [u32; 3] = [DWMWA_COLOR_DEFAULT; 3];

fn colors(p: Palette, active: bool) -> [u32; 3] {
    if p.contrast {
        return SYSTEM;
    }
    // COLORREF is 0x00BBGGRR. Keep the caption background independent of activation.
    let colorref = |c: Color32| u32::from_le_bytes([c.r(), c.g(), c.b(), 0]);
    [
        p.chrome,
        if active { p.ink } else { p.muted },
        if active { p.border } else { p.chrome },
    ]
    .map(colorref)
}

fn set_color(hwnd: HWND, attribute: DWMWINDOWATTRIBUTE, value: u32) -> i32 {
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            attribute as u32,
            (&raw const value).cast(),
            size_of::<u32>() as u32,
        )
    }
}

#[derive(Default)]
pub(crate) struct NativeCaption {
    // A handle is cached for equality only. Every native write uses the live eframe handle.
    attempted: Option<(NonZeroIsize, [u32; 3])>,
}
impl NativeCaption {
    pub(crate) fn invalidate(&mut self) {
        self.attempted = None;
    }

    pub(crate) fn sync(&mut self, window: &impl HasWindowHandle, ctx: &Context) {
        self.sync_with(window, ctx, set_color);
    }

    fn sync_with(
        &mut self,
        window: &impl HasWindowHandle,
        ctx: &Context,
        mut set: impl FnMut(HWND, DWMWINDOWATTRIBUTE, u32) -> i32,
    ) {
        let Ok(handle) = window.window_handle() else {
            self.invalidate();
            return;
        };
        let RawWindowHandle::Win32(root) = handle.as_raw() else {
            self.invalidate();
            return;
        };
        let active = ctx.input(|i| i.viewport().focused.unwrap_or(i.focused));
        let wanted = colors(Palette::get(ctx), active);
        if self.attempted == Some((root.hwnd, wanted)) {
            return;
        }
        self.attempted = Some((root.hwnd, wanted));
        let hwnd = root.hwnd.get() as HWND;
        if wanted != SYSTEM
            && ATTRS
                .into_iter()
                .zip(wanted)
                .all(|(a, v)| set(hwnd, a, v) >= 0)
        {
            return;
        }
        // High contrast, or a compositor which rejected part of the color scheme.
        // Reset the whole group so custom text is never left on a system-chosen background.
        for a in ATTRS {
            set(hwnd, a, DWMWA_COLOR_DEFAULT);
        }
    }
}

#[cfg(test)]
mod tests;
