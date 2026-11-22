use super::{HEADER, Layout};
use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    sync::atomic::{Ordering, fence},
};
use windows_sys::Win32::{
    Foundation::{HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0},
    System::{
        Memory::*,
        Threading::{
            MUTEX_MODIFY_STATE, OpenMutexW, ReleaseMutex, SYNCHRONIZATION_SYNCHRONIZE,
            WaitForSingleObject,
        },
    },
};

struct View(MEMORY_MAPPED_VIEW_ADDRESS);
impl View {
    fn map(h: HANDLE, len: usize) -> Option<Self> {
        let v = unsafe { MapViewOfFile(h, FILE_MAP_READ, 0, 0, len) };
        (!v.Value.is_null()).then(|| Self(v))
    }
    fn header(&self) -> [u8; HEADER] {
        // Every view used here was mapped with at least HEADER bytes.
        unsafe { self.0.Value.cast::<[u8; HEADER]>().read_volatile() }
    }
}
impl Drop for View {
    fn drop(&mut self) {
        unsafe {
            UnmapViewOfFile(self.0);
        }
    }
}
struct Guard(OwnedHandle);
impl Drop for Guard {
    fn drop(&mut self) {
        unsafe {
            ReleaseMutex(self.0.as_raw_handle());
        }
    }
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

pub(super) fn snapshot(name: &str, mutex: &str, now: u64) -> Option<Vec<u8>> {
    unsafe {
        let h = OpenFileMappingW(FILE_MAP_READ, 0, wide(name).as_ptr());
        if h.is_null() {
            return None;
        }
        let _handle = OwnedHandle::from_raw_handle(h);
        let m = OpenMutexW(
            SYNCHRONIZATION_SYNCHRONIZE | MUTEX_MODIFY_STATE,
            0,
            wide(mutex).as_ptr(),
        );
        let guard = if m.is_null() {
            None // Some installations expose the data but not the mutex to an ordinary user.
        } else {
            let owner = OwnedHandle::from_raw_handle(m);
            match WaitForSingleObject(m, 0) {
                WAIT_OBJECT_0 => Some(Guard(owner)),
                WAIT_ABANDONED => {
                    drop(Guard(owner));
                    return None;
                }
                _ => return None,
            }
        };
        let head = View::map(h, HEADER)?.header();
        let len = Layout::read(&head, now)?.length();
        // Map exactly the checked span. Windows rejects it if the actual section is shorter.
        let v = View::map(h, len)?;
        let copy = || {
            let mut b = vec![0u8; len];
            std::ptr::copy_nonoverlapping(v.0.Value.cast::<u8>(), b.as_mut_ptr(), len);
            b
        };
        let data = copy();
        fence(Ordering::SeqCst);
        if data[..HEADER] != head || (guard.is_none() && data != copy()) || v.header() != head {
            return None;
        }
        Some(data)
    }
}
