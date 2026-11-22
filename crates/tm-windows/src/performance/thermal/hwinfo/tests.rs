use super::*;
use crate::performance::diagnostics::Diagnostics;

const NOW: u64 = 1_799_000_000;
const RTX: &str = "NVIDIA GeForce RTX 5080";
const GROUP: &str = "GPU [#3]: NVIDIA GeForce RTX 5080: MSI";
type Row<'a> = (u32, u32, &'a str, &'a [u8], f64);

fn fixture(groups: &[&str], rows: &[Row<'_>]) -> Vec<u8> {
    // Current extended strides, a non-default header offset, padding between the two sections.
    let (s, stride, width) = (56, 392, 460);
    let r = s + groups.len() * stride + 12;
    let mut b = vec![0; r + width * rows.len()];
    b[..4].copy_from_slice(b"HWiS");
    b[4..8].copy_from_slice(&2u32.to_le_bytes());
    b[12..20].copy_from_slice(&NOW.to_le_bytes());
    for (i, value) in [s, stride, groups.len(), r, width, rows.len()]
        .into_iter()
        .enumerate()
    {
        b[20 + 4 * i..24 + 4 * i].copy_from_slice(&(value as u32).to_le_bytes());
    }
    for (i, g) in groups.iter().enumerate() {
        let start = s + stride * i + 8;
        b[start..start + g.len()].copy_from_slice(g.as_bytes());
    }
    for (i, &(owner, ty, label, unit, value)) in rows.iter().enumerate() {
        let row = &mut b[r + width * i..r + width * (i + 1)];
        row[0..4].copy_from_slice(&ty.to_le_bytes());
        row[4..8].copy_from_slice(&owner.to_le_bytes());
        row[12..12 + label.len()].copy_from_slice(label.as_bytes());
        row[140..164].copy_from_slice(b"GPU Hot Spot Temperature"); // user rename is irrelevant
        row[268..268 + unit.len()].copy_from_slice(unit);
        row[284..292].copy_from_slice(&value.to_le_bytes());
        row[300..308].copy_from_slice(&109.0f64.to_le_bytes()); // historical maximum is irrelevant
    }
    b
}
fn gpu(model: &str) -> Resource {
    let mut r = Resource::new("gpu", "", model, Kind::Gpu);
    r.diagnostics.vendor = Some(0x10de);
    r
}
fn value(d: &Diagnostics, key: &str) -> Option<f64> {
    d.get(key)?.series.value
}
#[test]
fn uses_the_current_typed_reading_of_the_exact_card_only_as_a_fallback() {
    let b = fixture(
        &[
            "CPU [#0]: Ryzen",
            GROUP,
            "GPU [#1]: NVIDIA GeForce RTX 5080 Laptop GPU",
        ],
        &[
            (0, 1, "GPU Hot Spot Temperature", b"C", 80.),
            (2, 1, "GPU Hot Spot Temperature", b"C", 99.),
            (1, 1, "GPU Temperature", b"C", 35.),
            (1, 1, "GPU Memory Junction Temperature", b"C", 92.),
            (1, 2, "GPU Core Voltage", b"V", 1.05),
            (1, 2, "GPU PCIe +12V Input Voltage", b"V", 12.3),
            (1, 5, "GPU 16-pin HVPWR Voltage", b"W", 12.5),
            (1, 2, "GPU 16-pin HVPWR Voltage", b"V", 11.94),
            (1, 1, "GPU Hot Spot Temperature", "°F".as_bytes(), 145.4),
        ],
    );
    let mut rs = [gpu(RTX)];
    apply(&b, NOW, &mut rs).unwrap();
    let d = &rs[0].diagnostics;
    assert_eq!(d.sensors.len(), 2);
    assert!((value(d, "gpu-hotspot").unwrap() - 63.).abs() < 0.001);
    assert_eq!(d.get("gpu-hotspot").unwrap().source, SOURCE);
    assert_eq!(value(d, "rail-input-hvpwr-v"), Some(11.94));
    let mut native = [gpu(RTX)];
    native[0]
        .diagnostics
        .sensor("rail-input-da-v", "", Unit::Volts, 11.86, "NVAPI");
    apply(&b, NOW, &mut native).unwrap();
    assert_eq!(native[0].diagnostics.connector_inputs().count(), 1);
    native[0].diagnostics = Diagnostics::default();
    native[0].diagnostics.vendor = Some(0x10de);
    native[0].diagnostics.sensor(
        "gpu-hotspot",
        "",
        Unit::Celsius,
        65.,
        "TM · NVIDIA / PawnIO",
    );
    apply(&b, NOW, &mut native).unwrap();
    assert_eq!(value(&native[0].diagnostics, "gpu-hotspot"), Some(65.));
    assert_eq!(
        native[0].diagnostics.get("gpu-hotspot").unwrap().source,
        "TM · NVIDIA / PawnIO"
    );
}
#[test]
fn ambiguous_cards_or_readings_and_unavailable_values_are_not_measurements() {
    let row = (0, 1, "GPU Hot Spot Temperature", &b"C"[..], 61.);
    let mut two = [gpu(RTX), gpu(RTX)];
    apply(&fixture(&[GROUP], &[row]), NOW, &mut two).unwrap();
    assert!(two.iter().all(|r| r.diagnostics.sensors.is_empty()));
    let mut one = [gpu(RTX)];
    for b in [
        fixture(&[GROUP, "GPU [#2]: NVIDIA GeForce RTX 5080"], &[row]),
        fixture(&[GROUP], &[row, (0, 1, row.2, b"C", 62.)]),
        fixture(
            &[GROUP],
            &[
                (0, 1, row.2, b"C", 255.),
                (0, 1, row.2, b"C", f64::NAN),
                (0, 1, row.2, b"%", 75.),
                (0, 2, "GPU 12VHPWR Voltage", b"V", 0.),
                (122, 1, row.2, b"C", 60.),
            ],
        ),
    ] {
        apply(&b, NOW, &mut one).unwrap();
        assert!(one[0].diagnostics.sensors.is_empty());
    }
}
#[test]
fn rejects_stale_quit_truncated_overlapping_or_oversized_publications() {
    let b = fixture(&[GROUP], &[(0, 1, "GPU Hot Spot Temperature", b"C", 61.)]);
    let mut rs = [gpu(RTX)];
    assert!(apply(&b, NOW - 1, &mut rs).is_none());
    assert!(apply(&b, NOW + 16, &mut rs).is_none());
    assert!(apply(&b[..b.len() - 1], NOW, &mut rs).is_none());
    for (i, v) in [
        (0, u32::from_le_bytes(*b"DEAD")),
        (4, 99),
        (20, 0),
        (24, 3),
        (32, 60),
        (36, u32::MAX),
        (40, u32::MAX),
    ] {
        let mut bad = b.clone();
        bad[i..i + 4].copy_from_slice(&v.to_le_bytes());
        assert!(apply(&bad, NOW, &mut rs).is_none());
    }
    assert!(rs[0].diagnostics.sensors.is_empty());
}
#[test]
fn windows_publication_can_appear_update_and_disappear_without_elevation() {
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    use windows_sys::Win32::System::Threading::{CreateMutexW, ReleaseMutex};
    use windows_sys::Win32::{Foundation::INVALID_HANDLE_VALUE, System::Memory::*};
    // Isolated name: this test neither creates nor interacts with the real HWiNFO feed.
    let name = format!(r"Local\Dufa.TM.Test.SM2.{}", std::process::id());
    let mutex = format!("{name}.Mutex");
    let wide: Vec<_> = name.encode_utf16().chain(Some(0)).collect();
    let data = fixture(
        &[GROUP],
        &[(0, 1, "GPU Hot Spot Temperature", b"\xb0C", 64.25)],
    );
    assert!(mapping::snapshot(&name, &mutex, NOW).is_none());
    unsafe {
        let h = CreateFileMappingW(
            INVALID_HANDLE_VALUE,
            std::ptr::null(),
            PAGE_READWRITE,
            0,
            data.len() as u32,
            wide.as_ptr(),
        );
        assert!(!h.is_null());
        let owner = OwnedHandle::from_raw_handle(h);
        let v = MapViewOfFile(h, FILE_MAP_WRITE, 0, 0, data.len());
        assert!(!v.Value.is_null());
        std::ptr::copy_nonoverlapping(data.as_ptr(), v.Value.cast(), data.len());
        let mut rs = [gpu(RTX)];
        let read = mapping::snapshot(&name, &mutex, NOW).unwrap();
        apply(&read, NOW, &mut rs).unwrap();
        assert_eq!(value(&rs[0].diagnostics, "gpu-hotspot"), Some(64.25));
        let m_name: Vec<_> = mutex.encode_utf16().chain(Some(0)).collect();
        let m = CreateMutexW(std::ptr::null(), 1, m_name.as_ptr());
        assert!(!m.is_null());
        let _m_owner = OwnedHandle::from_raw_handle(m);
        std::thread::scope(|scope| {
            let (tx, rx) = std::sync::mpsc::channel();
            let names = (&name, &mutex);
            scope.spawn(move || {
                let _ = tx.send(mapping::snapshot(names.0, names.1, NOW).is_none());
            });
            let skipped = rx.recv_timeout(std::time::Duration::from_secs(2));
            ReleaseMutex(m);
            assert_eq!(skipped, Ok(true), "a busy writer must not block sampling");
        });
        assert!(mapping::snapshot(&name, &mutex, NOW + 16).is_none());
        std::ptr::copy_nonoverlapping(
            (NOW + 16).to_le_bytes().as_ptr(),
            v.Value.cast::<u8>().add(12),
            8,
        );
        assert!(mapping::snapshot(&name, &mutex, NOW + 16).is_some());
        UnmapViewOfFile(v);
        drop(owner);
    }
    assert!(mapping::snapshot(&name, &mutex, NOW + 16).is_none());
}
