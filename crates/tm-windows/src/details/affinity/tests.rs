use super::*;
use std::mem::offset_of;
use windows_sys::Win32::System::SystemInformation::*;

fn record(group: u16, mask: usize) -> Vec<u8> {
    let offset = offset_of!(SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX, Anonymous);
    let at = offset + offset_of!(PROCESSOR_RELATIONSHIP, GroupMask);
    let mut b = vec![0; at + size_of::<GROUP_AFFINITY>()];
    let len = b.len() as u32;
    b[..4].copy_from_slice(&RelationProcessorCore.to_le_bytes());
    b[4..8].copy_from_slice(&len.to_le_bytes());
    let count = offset + offset_of!(PROCESSOR_RELATIONSHIP, GroupCount);
    b[count..count + 2].copy_from_slice(&1u16.to_le_bytes());
    b[at..at + size_of::<usize>()].copy_from_slice(&mask.to_le_bytes());
    let g = at + offset_of!(GROUP_AFFINITY, Group);
    b[g..g + 2].copy_from_slice(&group.to_le_bytes());
    b
}
#[test]
fn physical_cores_use_reported_siblings_even_if_bits_are_sparse_and_repeat_in_another_group() {
    let high = 1usize << (usize::BITS - 1);
    let data = [record(3, 4), record(3, high | 1), record(0, 5)].concat();
    let g = topology::parse(&data).unwrap();
    assert_eq!(g.len(), 2);
    assert_eq!((g[0].id, g[0].cores[0].mask), (0, 5));
    assert_eq!((g[1].id, g[1].available), (3, high | 5));
    assert_eq!(
        g[1].cores,
        [
            Core {
                index: 0,
                mask: high | 1
            },
            Core { index: 1, mask: 4 }
        ]
    );
    assert!(topology::parse(&data[..data.len() - 1]).is_err());
    assert!(topology::parse(&[record(0, 3), record(0, 2)].concat()).is_err());
    assert!(topology::parse(&record(0, 0)).is_err());
}
#[test]
fn constraints_are_group_local_and_thread_does_not_borrow_the_system_mask() {
    let owner = ProcessKey {
        pid: 123,
        created_at: Some(1),
    };
    let thread = Target::Thread(ThreadKey {
        owner,
        tid: 456,
        created_at: 2,
    });
    let topology = || topology::parse(&[record(0, 6), record(2, 3)].concat()).unwrap();
    let original = Binding { group: 2, mask: 1 };
    let s = snapshot(thread, topology(), &[2], Some((1, 3)), Some(original)).unwrap();
    assert!(!s.allows(Binding { group: 0, mask: 1 }) && !s.allows(Binding { group: 2, mask: 2 }));
    let multi = snapshot(thread, topology(), &[0, 2], None, Some(original)).unwrap();
    assert!(
        multi.allows(Binding { group: 0, mask: 4 }) && !multi.allows(Binding { group: 2, mask: 4 })
    );
    assert!(multi.is_change(original)); // Explicitly restrict to a single group on Windows 11.
    assert!(snapshot(Target::Process(owner), topology(), &[0, 2], None, None).is_err());
    assert!(snapshot(Target::Process(owner), topology(), &[2], None, None).is_err());
    assert_eq!(
        snapshot(thread, topology(), &[2], None, Some(original))
            .unwrap()
            .current,
        original
    );
    assert!(snapshot(thread, topology(), &[1], Some((1, 1)), Some(original)).is_err());
    assert!(!multi.allows(Binding { group: 2, mask: 0 }));
}
