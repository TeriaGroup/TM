use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::{null, null_mut},
};
use windows_sys::{
    Win32::{
        Devices::{DeviceAndDriverInstallation::*, Properties::*},
        Foundation::{DEVPROPKEY, INVALID_HANDLE_VALUE},
        Storage::FileSystem::*,
        System::IO::DeviceIoControl,
    },
    core::GUID,
};

/// A short-lived handle for metadata queries only. Never holds up safe removal between samples.
pub(super) struct Device(OwnedHandle);
impl Device {
    pub fn is_asleep(&self) -> bool {
        use windows_sys::Win32::System::Power::GetDevicePowerState;
        let mut on = 0;
        unsafe { GetDevicePowerState(self.0.as_raw_handle(), &mut on) != 0 && on == 0 }
    }

    pub fn open(path: &[u16]) -> Option<Self> {
        Self::with_access(path, 0)
    }
    pub fn open_read(path: &[u16]) -> Option<Self> {
        Self::with_access(path, windows_sys::Win32::Foundation::GENERIC_READ)
    }
    fn with_access(path: &[u16], access: u32) -> Option<Self> {
        if path.last() != Some(&0) {
            return None;
        }
        let h = unsafe {
            CreateFileW(
                path.as_ptr(),
                access,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                null(),
                OPEN_EXISTING,
                0,
                null_mut(),
            )
        };
        (h != INVALID_HANDLE_VALUE).then(|| Self(unsafe { OwnedHandle::from_raw_handle(h) }))
    }

    /// The buffered IOCTLs used here accept their input at the beginning of the output buffer.
    pub fn query<'a>(&self, code: u32, input: usize, buf: &'a mut [u8]) -> Option<&'a [u8]> {
        let size = u32::try_from(buf.len()).ok()?;
        let input = u32::try_from(input).ok().filter(|n| *n <= size)?;
        let p = buf.as_mut_ptr().cast();
        let mut used = 0;
        let ok = unsafe {
            DeviceIoControl(
                self.0.as_raw_handle(),
                code,
                if input == 0 { null() } else { p },
                input,
                p,
                size,
                &mut used,
                null_mut(),
            )
        };
        if ok == 0 {
            None
        } else {
            buf.get(..used as usize)
        }
    }
}

pub(super) fn word(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(*bytes.get(offset..)?.first_chunk()?))
}

/// Present interface paths, optionally restricted to one PnP instance (e.g. a particular hub).
pub(super) fn interfaces(class: &GUID, instance: Option<&[u16]>) -> Vec<Vec<u16>> {
    if instance.is_some_and(|s| s.last() != Some(&0)) {
        return vec![];
    }
    let instance = instance.map_or(null(), |s| s.as_ptr());
    let flags = CM_GET_DEVICE_INTERFACE_LIST_PRESENT;
    for _ in 0..2 {
        let mut len = 0;
        if unsafe { CM_Get_Device_Interface_List_SizeW(&mut len, class, instance, flags) }
            != CR_SUCCESS
            || !(2..=1_048_576).contains(&len)
        {
            break;
        }
        let mut buf = vec![0; len as usize];
        match unsafe {
            CM_Get_Device_Interface_ListW(class, instance, buf.as_mut_ptr(), len, flags)
        } {
            CR_SUCCESS => {
                return buf
                    .split_inclusive(|c| *c == 0)
                    .take_while(|p| p.len() > 1 && p.last() == Some(&0))
                    .map(<[u16]>::to_vec)
                    .collect();
            }
            CR_BUFFER_SMALL => continue, // device arrived between size and list
            _ => break,
        }
    }
    vec![]
}

#[derive(Clone, Copy)]
pub(super) struct Node(u32);
impl Node {
    pub fn locate(id: &[u16]) -> Option<Self> {
        if id.first() == Some(&0) || id.last() != Some(&0) {
            return None;
        }
        let mut node = 0;
        (unsafe { CM_Locate_DevNodeW(&mut node, id.as_ptr(), CM_LOCATE_DEVNODE_NORMAL) }
            == CR_SUCCESS)
            .then_some(Self(node))
    }

    pub fn from_interface(path: &[u16]) -> Option<Self> {
        if path.last() != Some(&0) {
            return None;
        }
        let mut id = [0u16; MAX_DEVICE_ID_LEN as usize];
        let mut bytes = size_of_val(&id) as u32;
        let mut ty = 0;
        let status = unsafe {
            CM_Get_Device_Interface_PropertyW(
                path.as_ptr(),
                &DEVPKEY_Device_InstanceId,
                &mut ty,
                id.as_mut_ptr().cast(),
                &mut bytes,
                0,
            )
        };
        if status != CR_SUCCESS || ty != DEVPROP_TYPE_STRING || !bytes.is_multiple_of(2) {
            return None;
        }
        Self::locate(id.get(..bytes as usize / 2)?)
    }

    pub fn id(self) -> Option<Vec<u16>> {
        let mut buf = [0; MAX_DEVICE_ID_LEN as usize];
        if unsafe { CM_Get_Device_IDW(self.0, buf.as_mut_ptr(), MAX_DEVICE_ID_LEN, 0) }
            != CR_SUCCESS
        {
            return None;
        }
        Some(buf[..=buf.iter().position(|c| *c == 0)?].to_vec())
    }

    pub fn parent(self) -> Option<Self> {
        let mut parent = 0;
        (unsafe { CM_Get_Parent(&mut parent, self.0, 0) } == CR_SUCCESS).then_some(Self(parent))
    }

    pub fn number(self, key: &DEVPROPKEY) -> Option<u32> {
        let mut buf = [0u8; 4];
        let mut size = 4;
        let mut ty = 0;
        let status = unsafe {
            CM_Get_DevNode_PropertyW(self.0, key, &mut ty, buf.as_mut_ptr(), &mut size, 0)
        };
        (status == CR_SUCCESS && ty == DEVPROP_TYPE_UINT32 && size == 4)
            .then(|| u32::from_le_bytes(buf))
    }

    pub fn text(self, key: &DEVPROPKEY) -> Option<String> {
        let mut words = [0u16; 1024];
        let mut bytes = size_of_val(&words) as u32;
        let mut ty = 0;
        if unsafe {
            CM_Get_DevNode_PropertyW(
                self.0,
                key,
                &mut ty,
                words.as_mut_ptr().cast(),
                &mut bytes,
                0,
            )
        } != CR_SUCCESS
            || ty != DEVPROP_TYPE_STRING
            || !bytes.is_multiple_of(2)
        {
            return None;
        }
        let value = super::wide_text(words.get(..bytes as usize / 2)?)
            .trim()
            .to_owned();
        (!value.is_empty()).then_some(value)
    }
    pub fn filetime(self, key: &DEVPROPKEY) -> Option<u64> {
        let mut buf = [0u8; 8];
        let mut bytes = 8;
        let mut ty = 0;
        let ok = unsafe {
            CM_Get_DevNode_PropertyW(self.0, key, &mut ty, buf.as_mut_ptr(), &mut bytes, 0)
        };
        (ok == CR_SUCCESS && ty == DEVPROP_TYPE_FILETIME && bytes == 8)
            .then(|| u64::from_le_bytes(buf))
    }

    pub fn is_nvme_controller(self) -> bool {
        let mut buf = [0u16; 1024];
        let mut size = size_of_val(&buf) as u32;
        let mut ty = 0;
        let status = unsafe {
            CM_Get_DevNode_PropertyW(
                self.0,
                &DEVPKEY_Device_CompatibleIds,
                &mut ty,
                buf.as_mut_ptr().cast(),
                &mut size,
                0,
            )
        };
        status == CR_SUCCESS
            && ty == DEVPROP_TYPE_STRING_LIST
            && buf.get(..size as usize / 2).is_some_and(|ids| {
                ids.split(|c| *c == 0)
                    .any(|id| String::from_utf16_lossy(id).eq_ignore_ascii_case(r"PCI\CC_010802"))
            })
    }
}
