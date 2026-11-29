//! Read-only, buffered battery class queries. A zero timeout requests the current
//! tag/status rather than waiting for insertion, a threshold or a power transition.
use super::super::pnp::{Device, word};
use std::mem::{offset_of, size_of};
use windows_sys::Win32::System::Power::*;

fn request<'a>(
    device: &Device,
    code: u32,
    input: &[u32],
    buffer: &'a mut [u8],
) -> Option<&'a [u8]> {
    let size = size_of_val(input);
    for (dst, value) in buffer.get_mut(..size)?.chunks_exact_mut(4).zip(input) {
        dst.copy_from_slice(&value.to_le_bytes());
    }
    device.query(code, size, buffer)
}

pub(super) fn tag(device: &Device) -> Option<u32> {
    let mut buf = [0; 4];
    word(request(device, IOCTL_BATTERY_QUERY_TAG, &[0], &mut buf)?, 0)
        .filter(|&tag| tag != BATTERY_TAG_INVALID)
}
fn info<'a>(
    device: &Device,
    tag: u32,
    level: BATTERY_QUERY_INFORMATION_LEVEL,
    buf: &'a mut [u8],
) -> Option<&'a [u8]> {
    request(
        device,
        IOCTL_BATTERY_QUERY_INFORMATION,
        &[tag, level as u32, 0],
        buf,
    )
}
pub(super) fn information(device: &Device, tag: u32) -> Option<BATTERY_INFORMATION> {
    let mut buf = [0; size_of::<BATTERY_INFORMATION>()];
    decode_information(info(device, tag, BatteryInformation, &mut buf)?)
}
pub(super) fn decode_information(bytes: &[u8]) -> Option<BATTERY_INFORMATION> {
    Some(BATTERY_INFORMATION {
        Capabilities: word(bytes, offset_of!(BATTERY_INFORMATION, Capabilities))?,
        Chemistry: *bytes
            .get(offset_of!(BATTERY_INFORMATION, Chemistry)..)?
            .first_chunk()?,
        DesignedCapacity: word(bytes, offset_of!(BATTERY_INFORMATION, DesignedCapacity))?,
        FullChargedCapacity: word(bytes, offset_of!(BATTERY_INFORMATION, FullChargedCapacity))?,
        CycleCount: word(bytes, offset_of!(BATTERY_INFORMATION, CycleCount))?,
        ..Default::default()
    })
}
pub(super) fn text(
    device: &Device,
    tag: u32,
    level: BATTERY_QUERY_INFORMATION_LEVEL,
) -> Option<String> {
    let mut buf = [0; 1024];
    let bytes = info(device, tag, level, &mut buf)?;
    if !bytes.len().is_multiple_of(2) {
        return None;
    }
    let wide: Vec<_> = bytes
        .chunks_exact(2)
        .map(|w| u16::from_le_bytes([w[0], w[1]]))
        .take_while(|&c| c != 0)
        .collect();
    let value = String::from_utf16(&wide).ok()?.trim().to_owned();
    (!value.is_empty() && !value.chars().any(char::is_control)).then_some(value)
}
pub(super) fn status(device: &Device, tag: u32) -> Option<BATTERY_STATUS> {
    let mut buf = [0; size_of::<BATTERY_WAIT_STATUS>()];
    decode_status(request(
        device,
        IOCTL_BATTERY_QUERY_STATUS,
        &[tag, 0, 0, 0, 0],
        &mut buf,
    )?)
}
pub(super) fn decode_status(bytes: &[u8]) -> Option<BATTERY_STATUS> {
    Some(BATTERY_STATUS {
        PowerState: word(bytes, 0)?,
        Capacity: word(bytes, 4)?,
        Voltage: word(bytes, 8)?,
        Rate: word(bytes, 12)? as i32,
    })
}
pub(super) fn remaining(device: &Device, tag: u32) -> Option<u32> {
    let mut buf = [0; size_of::<BATTERY_QUERY_INFORMATION>()];
    word(info(device, tag, BatteryEstimatedTime, &mut buf)?, 0)
}
