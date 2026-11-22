use super::{Core, Group, inconsistent};
use std::{
    collections::BTreeMap,
    io,
    mem::{offset_of, size_of},
};
use windows_sys::Win32::{Foundation::ERROR_INSUFFICIENT_BUFFER, System::SystemInformation::*};

pub(super) fn read() -> io::Result<Vec<Group>> {
    let mut bytes = 0;
    let ok = unsafe {
        GetLogicalProcessorInformationEx(RelationProcessorCore, std::ptr::null_mut(), &mut bytes)
    };
    if ok == 0 {
        let e = io::Error::last_os_error();
        if e.raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER as i32) {
            return Err(e);
        }
    }
    for _ in 0..4 {
        if !(8..=16 * 1024 * 1024).contains(&bytes) {
            return Err(inconsistent());
        }
        let mut data = vec![0usize; (bytes as usize).div_ceil(size_of::<usize>())];
        if unsafe {
            GetLogicalProcessorInformationEx(
                RelationProcessorCore,
                data.as_mut_ptr().cast(),
                &mut bytes,
            )
        } != 0
        {
            if bytes as usize > size_of_val(data.as_slice()) {
                return Err(inconsistent());
            }
            return parse(unsafe {
                std::slice::from_raw_parts(data.as_ptr().cast(), bytes as usize)
            });
        }
        let e = io::Error::last_os_error();
        if e.raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER as i32) {
            return Err(e);
        }
    }
    Err(inconsistent())
}
const BODY: usize = offset_of!(SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX, Anonymous);
const COUNT: usize = BODY + offset_of!(PROCESSOR_RELATIONSHIP, GroupCount);
const FIRST: usize = BODY + offset_of!(PROCESSOR_RELATIONSHIP, GroupMask);
pub(super) fn parse(mut data: &[u8]) -> io::Result<Vec<Group>> {
    let mut groups = BTreeMap::<u16, Group>::new();
    while !data.is_empty() {
        let header = data.first_chunk::<8>().ok_or_else(inconsistent)?;
        let size = u32::from_le_bytes(header[4..].try_into().unwrap()) as usize;
        if i32::from_le_bytes(header[..4].try_into().unwrap()) != RelationProcessorCore
            || size < FIRST + size_of::<GROUP_AFFINITY>()
        {
            return Err(inconsistent());
        }
        let (record, next) = data.split_at_checked(size).ok_or_else(inconsistent)?;
        // A RelationProcessorCore record belongs to exactly one group, even on multi-socket PCs.
        if u16::from_le_bytes(record[COUNT..COUNT + 2].try_into().unwrap()) != 1 {
            return Err(inconsistent());
        }
        let a = unsafe {
            record
                .as_ptr()
                .add(FIRST)
                .cast::<GROUP_AFFINITY>()
                .read_unaligned()
        };
        let g = groups.entry(a.Group).or_insert_with(|| Group {
            id: a.Group,
            available: 0,
            cores: Vec::new(),
        });
        if a.Mask == 0 || g.available & a.Mask != 0 {
            return Err(inconsistent());
        }
        g.available |= a.Mask;
        g.cores.push(Core {
            index: 0,
            mask: a.Mask,
        });
        data = next;
    }
    if groups.is_empty() {
        return Err(inconsistent());
    }
    for g in groups.values_mut() {
        g.cores.sort_unstable_by_key(|c| c.mask.trailing_zeros());
        for (i, c) in g.cores.iter_mut().enumerate() {
            c.index = i;
        }
    }
    Ok(groups.into_values().collect())
}
