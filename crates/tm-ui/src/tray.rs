use std::{
    cell::{Cell, RefCell},
    mem::size_of,
    ptr,
};
use tm_windows::i18n::fmt_tr;
use windows_sys::{
    Win32::{
        Foundation::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::w,
};

const CALLBACK: u32 = WM_APP + 513;
const HIDE: u32 = WM_APP + 514;
const SUBCLASS: usize = 0x544d;
const EPISODE_HOTKEY: i32 = 0x544e;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey, VK_F9,
};
struct State {
    hotkey: Cell<bool>,
    recorder: crate::performance::diagnosis::Shared,
    window: HWND,
    hide_minimized: Cell<bool>,
    installed: Cell<bool>,
    recreated: u32,
    v4: Cell<bool>,
    changed: Cell<bool>,
    page: Cell<Option<crate::shell::Page>>,
    ctx: eframe::egui::Context,
    tip: RefCell<String>,
}
pub struct Tray(Box<State>);

impl State {
    fn data(&self, text: &str) -> NOTIFYICONDATAW {
        let mut tip = [0; 128];
        for (out, ch) in tip[..127].iter_mut().zip(text.encode_utf16()) {
            *out = ch;
        }
        NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.window,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_TIP | NIF_ICON | NIF_SHOWTIP,
            uCallbackMessage: CALLBACK,
            hIcon: unsafe { LoadIconW(GetModuleHandleW(ptr::null()), 101 as *const u16) },
            szTip: tip,
            ..Default::default()
        }
    }
    fn install(&self) {
        let mut data = self.data(&self.tip.borrow());
        let ok = unsafe { Shell_NotifyIconW(NIM_ADD, &data) } != 0;
        data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        self.v4
            .set(ok && unsafe { Shell_NotifyIconW(NIM_SETVERSION, &data) } != 0);
        self.installed.set(ok);
        if !ok && self.hide_minimized.get() && unsafe { IsWindowVisible(self.window) == 0 } {
            unsafe {
                ShowWindow(self.window, SW_RESTORE);
            }
        }
    }
}
impl Tray {
    pub fn new(
        hwnd: HWND,
        ctx: eframe::egui::Context,
        recorder: crate::performance::diagnosis::Shared,
    ) -> Option<Self> {
        let state = Box::new(State {
            hotkey: Cell::new(false),
            recorder,
            window: hwnd,
            hide_minimized: Cell::new(false),
            installed: Cell::new(false),
            recreated: unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) },
            changed: Cell::new(false),
            page: Cell::new(None),
            v4: Cell::new(false),
            ctx,
            tip: RefCell::new("Диспетчер задач".into()),
        });
        if unsafe {
            SetWindowSubclass(
                hwnd,
                Some(procedure),
                SUBCLASS,
                (&raw const *state) as usize,
            )
        } == 0
        {
            return None;
        }
        state.hotkey.set(
            unsafe {
                RegisterHotKey(
                    hwnd,
                    EPISODE_HOTKEY,
                    MOD_CONTROL | MOD_ALT | MOD_NOREPEAT,
                    u32::from(VK_F9),
                )
            } != 0,
        );
        state.install();
        Some(Self(state))
    }
    pub fn hide_minimized(&self, hide: bool) {
        self.0.hide_minimized.set(hide);
    }
    pub fn appearance_changed(&self) -> bool {
        self.0.changed.replace(false)
    }
    pub fn has_hotkey(&self) -> bool {
        self.0.hotkey.get()
    }
    pub fn take_page(&self) -> Option<crate::shell::Page> {
        self.0.page.take()
    }
    pub fn update(&self, cpu: Option<f32>, memory: Option<f32>, paused: bool) {
        let format =
            |v: Option<f32>| tm_windows::performance::Unit::Percent.format(v.map(f64::from));
        let tip = fmt_tr(
            "Диспетчер задач{0}\nЦП: {1}\nПамять: {2}",
            &[
                if paused {
                    tm_windows::i18n::tr(" · пауза").to_string()
                } else {
                    String::new()
                },
                format(cpu),
                format(memory),
            ],
        );
        if *self.0.tip.borrow() == tip {
            return;
        }
        let mut data = self.0.data(&tip);
        self.0.tip.replace(tip);
        data.uFlags = NIF_TIP | NIF_SHOWTIP;
        if self.0.installed.get() {
            unsafe {
                Shell_NotifyIconW(NIM_MODIFY, &data);
            }
        }
    }
}
impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            if self.0.hotkey.get() {
                UnregisterHotKey(self.0.window, EPISODE_HOTKEY);
            }
            RemoveWindowSubclass(self.0.window, Some(procedure), SUBCLASS);
            Shell_NotifyIconW(NIM_DELETE, &self.0.data(""));
        }
    }
}
unsafe extern "system" fn procedure(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _id: usize,
    data: usize,
) -> LRESULT {
    let state = unsafe { &*(data as *const State) };
    unsafe {
        if msg == state.recreated && msg != 0 {
            state.install();
        }
        match msg {
            WM_HOTKEY if wp == EPISODE_HOTKEY as usize => {
                let mark = std::time::Instant::now();
                if let Ok(mut data) = state.recorder.lock() {
                    data.mark(mark);
                }
                state.ctx.request_repaint();
                return 0;
            }
            WM_SETTINGCHANGE
            | WM_THEMECHANGED
            | WM_SYSCOLORCHANGE
            | WM_DWMCOMPOSITIONCHANGED
            | WM_DWMCOLORIZATIONCOLORCHANGED => {
                state.changed.set(true);
                state.ctx.request_repaint();
            }
            WM_SIZE
                if wp == SIZE_MINIMIZED as usize
                    && state.hide_minimized.get()
                    && state.installed.get() =>
            {
                PostMessageW(hwnd, HIDE, 0, 0);
            }
            HIDE if IsIconic(hwnd) != 0 && state.hide_minimized.get() && state.installed.get() => {
                ShowWindow(hwnd, SW_HIDE);
                return 0;
            }
            CALLBACK if activate_event(state.v4.get(), lp) => {
                crate::instance::activate(hwnd);
                return 0;
            }
            CALLBACK
                if if state.v4.get() {
                    lp as u32 & 0xffff == WM_CONTEXTMENU
                } else {
                    lp as u32 == WM_RBUTTONUP
                } =>
            {
                let menu = CreatePopupMenu();
                if !menu.is_null() {
                    AppendMenuW(menu, MF_STRING, 1, w!("Открыть диспетчер задач"));
                    AppendMenuW(menu, MF_STRING, 3, w!("Производительность"));
                    AppendMenuW(menu, MF_STRING, 4, w!("Параметры"));
                    AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
                    AppendMenuW(menu, MF_STRING, 2, w!("Выход"));
                    let mut pos = POINT::default();
                    if state.v4.get() {
                        pos.x = wp as u16 as i16 as i32;
                        pos.y = (wp >> 16) as u16 as i16 as i32;
                    }
                    if !state.v4.get() || pos.x == -1 && pos.y == -1 {
                        let id = NOTIFYICONIDENTIFIER {
                            cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32,
                            hWnd: hwnd,
                            uID: 1,
                            ..Default::default()
                        };
                        let mut rect = RECT::default();
                        if state.v4.get() && Shell_NotifyIconGetRect(&id, &mut rect) == 0 {
                            pos.x = rect.left;
                            pos.y = rect.top;
                        } else {
                            GetCursorPos(&mut pos);
                        }
                    }
                    SetForegroundWindow(hwnd);
                    let selected = TrackPopupMenu(
                        menu,
                        TPM_RETURNCMD | TPM_RIGHTBUTTON,
                        pos.x,
                        pos.y,
                        0,
                        hwnd,
                        ptr::null(),
                    );
                    DestroyMenu(menu);
                    if matches!(selected, 1 | 3 | 4) {
                        state.page.set(match selected {
                            3 => Some(crate::shell::Page::Performance),
                            4 => Some(crate::shell::Page::Settings),
                            _ => None,
                        });
                        crate::instance::activate(hwnd);
                        state.ctx.request_repaint();
                    } else if selected == 2 {
                        PostMessageW(hwnd, WM_CLOSE, 0, 0);
                    } else {
                        Shell_NotifyIconW(NIM_SETFOCUS, &state.data(""));
                    }
                }
                return 0;
            }
            WM_NCDESTROY => {
                RemoveWindowSubclass(hwnd, Some(procedure), SUBCLASS);
            }
            _ => {}
        }
        DefSubclassProc(hwnd, msg, wp, lp)
    }
}
fn activate_event(v4: bool, lp: LPARAM) -> bool {
    // ShellAPI.h: NIN_KEYSELECT = NIN_SELECT | NINF_KEY (1).
    if v4 {
        matches!(lp as u32&0xffff, e if e==NIN_SELECT || e==(NIN_SELECT|1))
    } else {
        lp as u32 == WM_LBUTTONUP
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explorer_keyboard_and_mouse_callbacks_use_the_negotiated_version() {
        let packed = |ev| ((13u32 << 16) | ev) as LPARAM;
        assert!(activate_event(true, packed(NIN_SELECT)));
        assert!(activate_event(true, packed(NIN_SELECT | 1)));
        assert!(!activate_event(true, packed(WM_CONTEXTMENU)));
        assert!(!activate_event(true, packed(WM_LBUTTONUP)));
        assert!(activate_event(false, WM_LBUTTONUP as LPARAM));
    }
}
