//! Keep the HWND responsive even while D3D waits for VRAM or Windows runs a modal resize loop.
use std::{
    io, ptr,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
};
use windows_sys::{
    Win32::{
        Foundation::{
            ERROR_CLASS_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, RECT, WPARAM,
        },
        Graphics::Gdi::{BLACK_BRUSH, GetStockObject},
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::*,
    },
    core::w,
};

const SURFACE_ID: i32 = 1;
const FINISH: u32 = WM_APP + 1;

// Fit a 16:9 image without stretching, including on portrait and ultrawide displays.
fn fit(w: i32, h: i32) -> [i32; 4] {
    let width = i64::from(w).min(i64::from(h) * 16 / 9) as i32;
    let height = i64::from(h).min(i64::from(w) * 9 / 16) as i32;
    [(w - width) / 2, (h - height) / 2, width, height]
}
unsafe fn layout(frame: HWND, surface: HWND) {
    unsafe {
        let mut r = RECT::default();
        if GetClientRect(frame, &mut r) != 0 {
            let [x, y, w, h] = fit(r.right, r.bottom);
            SetWindowPos(
                surface,
                ptr::null_mut(),
                x,
                y,
                w,
                h,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
}
unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_NCCREATE => {
                // `with_window` joins this thread before the borrowed stop flag can go out of scope.
                let create = &*(lp as *const CREATESTRUCTW);
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_CLOSE | WM_KEYDOWN if msg == WM_CLOSE || wp == 0x1b => {
                let stop = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const AtomicBool;
                if let Some(stop) = stop.as_ref() {
                    stop.store(true, Ordering::Relaxed);
                }
                ShowWindow(hwnd, SW_HIDE);
                0 // Destroy only after the renderer has released the swap chain.
            }
            WM_SIZE => {
                let surface = GetDlgItem(hwnd, SURFACE_ID);
                if !surface.is_null() {
                    layout(hwnd, surface);
                }
                0
            }
            FINISH => {
                DestroyWindow(hwnd);
                0
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}
pub(super) struct Window {
    frame: HWND,
    pub surface: HWND,
}
impl Window {
    pub fn show(&self) {
        unsafe {
            ShowWindowAsync(self.frame, SW_SHOWNORMAL);
        }
    }
    pub fn minimized(&self) -> bool {
        unsafe { IsIconic(self.frame) != 0 }
    }
}
impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            PostMessageW(self.frame, FINISH, 0, 0);
        }
    }
}

fn create(stop: &AtomicBool) -> io::Result<(HWND, HWND)> {
    unsafe {
        let instance = GetModuleHandleW(ptr::null());
        let class = w!("TM.VramScene");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance,
            lpszClassName: class,
            hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
            hbrBackground: GetStockObject(BLACK_BRUSH).cast(),
            ..Default::default()
        };
        if RegisterClassW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(io::Error::last_os_error());
        }
        let frame = CreateWindowExW(
            0,
            class,
            w!("TM · Сцена 4K — Esc: остановить тест"),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            960,
            580,
            ptr::null_mut(),
            ptr::null_mut(),
            instance,
            ptr::from_ref(stop).cast(),
        );
        if frame.is_null() {
            return Err(io::Error::last_os_error());
        }
        let surface = CreateWindowExW(
            0,
            w!("STATIC"),
            ptr::null(),
            WS_CHILD | WS_VISIBLE | WS_DISABLED,
            0,
            0,
            1,
            1,
            frame,
            SURFACE_ID as usize as HMENU,
            instance,
            ptr::null(),
        );
        if surface.is_null() {
            let err = io::Error::last_os_error();
            DestroyWindow(frame);
            return Err(err);
        }
        layout(frame, surface);
        Ok((frame, surface))
    }
}
pub(super) fn with_window<T>(
    stop: &AtomicBool,
    work: impl FnOnce(&Window) -> Result<T, String>,
) -> Result<T, String> {
    thread::scope(|scope| {
        let (tx, rx) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("tm-scene-window".into())
            .spawn_scoped(scope, move || {
                let (frame, surface) = match create(stop) {
                    Ok(handles) => handles,
                    Err(err) => {
                        let _ = tx.send(Err(err));
                        return;
                    }
                };
                // HWND values may be passed between threads. All creation/destruction stays here.
                if tx.send(Ok((frame as usize, surface as usize))).is_err() {
                    unsafe {
                        DestroyWindow(frame);
                    }
                    return;
                }
                unsafe {
                    let mut msg = MSG::default();
                    while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
            })
            .map_err(|e| crate::i18n::fmt_tr("Поток окна сцены: {0}", &[e.to_string()]))?;
        let (frame, surface) = rx
            .recv()
            .map_err(|e| e.to_string())?
            .map_err(|e| crate::i18n::fmt_tr("Создание окна сцены: {0}", &[e.to_string()]))?;
        let window = Window {
            frame: frame as HWND,
            surface: surface as HWND,
        };
        work(&window)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fit_keeps_scene_proportions_and_centres_it() {
        assert_eq!(fit(3840, 2160), [0, 0, 3840, 2160]);
        assert_eq!(fit(2560, 1080), [320, 0, 1920, 1080]);
        assert_eq!(fit(1080, 1920), [0, 656, 1080, 607]);
        assert_eq!(fit(0, 0), [0; 4]);
    }
    #[test]
    fn closing_scene_cancels_run_before_destroying_the_surface() {
        let stop = AtomicBool::new(false);
        let frame = with_window(&stop, |w| {
            unsafe {
                SendMessageW(w.frame, WM_CLOSE, 0, 0);
            }
            assert!(stop.load(Ordering::Relaxed));
            assert_ne!(unsafe { IsWindow(w.surface) }, 0);
            Ok(w.frame)
        })
        .unwrap();
        assert_eq!(unsafe { IsWindow(frame) }, 0);
    }
}
