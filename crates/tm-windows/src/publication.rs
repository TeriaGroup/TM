//! Read-only service publications: request a refresh, then copy one committed frame.
use std::{
    os::windows::io::{FromRawHandle, OwnedHandle},
    sync::atomic::{AtomicU32, Ordering, fence},
};
use windows_sys::Win32::System::{
    Memory::*,
    Threading::{EVENT_MODIFY_STATE, OpenEventW, SetEvent},
};

pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
struct View(MEMORY_MAPPED_VIEW_ADDRESS);
impl Drop for View {
    fn drop(&mut self) {
        unsafe {
            UnmapViewOfFile(self.0);
        }
    }
}
pub(crate) fn request(name: &str) -> std::io::Result<()> {
    unsafe {
        let h = OpenEventW(
            EVENT_MODIFY_STATE,
            0,
            wide(&format!("{name}.Refresh")).as_ptr(),
        );
        if h.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        let _owner = OwnedHandle::from_raw_handle(h);
        if SetEvent(h) == 0 {
            Err(std::io::Error::last_os_error())
        } else {
            Ok(())
        }
    }
}
pub(crate) fn snapshot(name: &str, capacity: usize) -> Option<(u32, Vec<u8>)> {
    unsafe {
        let h = OpenFileMappingW(FILE_MAP_READ, 0, wide(name).as_ptr());
        if h.is_null() {
            return None;
        }
        let _owner = OwnedHandle::from_raw_handle(h);
        let v = MapViewOfFile(h, FILE_MAP_READ, 0, 0, capacity);
        if v.Value.is_null() {
            return None;
        }
        let view = View(v);
        let p = view.0.Value.cast::<u8>();
        let sequence = &*p.cast::<AtomicU32>();
        let before = sequence.load(Ordering::Acquire);
        if before == 0 || before & 1 != 0 {
            return None;
        }
        let len = p.add(4).cast::<u32>().read_volatile() as usize;
        if !(2..=capacity - 8).contains(&len) {
            return None;
        }
        let mut b = vec![0; len];
        std::ptr::copy_nonoverlapping(p.add(8), b.as_mut_ptr(), len);
        fence(Ordering::SeqCst);
        (sequence.load(Ordering::Acquire) == before).then_some((before, b))
    }
}
