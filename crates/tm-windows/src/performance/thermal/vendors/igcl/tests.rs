use super::*;

fn double(units: u32, v: f64) -> Item {
    Item {
        supported: 1,
        units,
        ty: 9,
        value: v.to_bits(),
    }
}
#[test]
fn telemetry_versions_keep_typed_rails_and_temperatures_separate() {
    fn frame<const N: usize>(d: &mut Diagnostics) {
        let mut t: Telemetry<N> = unsafe { zeroed() };
        t.version = 1;
        t.core_clock = double(0, 1275.);
        t.mem_clock = double(2, 16000.); // MT/s is not MHz
        t.fans[1] = double(9, 0.);
        t.fans[3] = double(11, 40.); // PWM percent is not RPM
        t.core_v = Item {
            supported: 1,
            units: 13,
            ty: 5,
            value: 975,
        }; // mV
        t.mem_v = double(3, 1.2);
        t.die_max = double(5, 68.5);
        t.mem_t = Item {
            supported: 1,
            units: 5,
            ty: 8,
            value: u64::from(62.25f32.to_bits()),
        };
        t.vr_t = double(5, f64::NAN);
        t.mem_vr_t = double(11, 82.0); // percent is not Celsius
        t.psus[0].supported = 1;
        t.psus[0].kind = 1;
        t.psus[0].voltage = double(3, 11.75);
        t.psus[3].supported = 1;
        t.psus[3].kind = 3;
        t.psus[3].voltage = double(3, 12.12);
        t.psus[2].kind = 2;
        t.psus[2].voltage = double(3, 12.45); // PSU itself not supported
        t.psus[4].supported = 1;
        t.psus[4].kind = 2;
        t.psus[4]._energy = double(6, 12.);
        t.publish(d);
    }
    let mut a = Diagnostics::default();
    frame::<0>(&mut a);
    let mut b = Diagnostics::default();
    frame::<5>(&mut b);
    for d in [a, b] {
        assert_eq!(d.sensors.len(), 8);
        assert_eq!(d.get("gpu-clock").unwrap().series.value, Some(1275.));
        assert_eq!(d.get("gpu-fan-2").unwrap().series.value, Some(0.));
        assert!(d.get("gpu-mem-clock").is_none());
        assert_eq!(d.get("gpu-core-v").unwrap().series.value, Some(0.975));
        assert_eq!(d.get("gpu-hotspot").unwrap().series.value, Some(68.5));
        assert_eq!(d.get("gpu-vram-temp").unwrap().series.value, Some(62.25));
        assert_eq!(
            d.get("rail-slot-igcl-0-v").unwrap().series.value,
            Some(11.75)
        );
        assert_eq!(d.connector_inputs().count(), 1);
        assert_eq!(
            d.get("rail-input-igcl-3-v").unwrap().series.value,
            Some(12.12)
        );
    }
}
#[test]
fn driver_utilization_needs_two_compatible_samples_and_valid_deltas_per_engine() {
    unsafe extern "C" fn counters(h: Handle, t: *mut Telemetry<0>) -> u32 {
        let (stamp, counters) = unsafe { *h.cast::<(f64, [f64; 3])>() };
        let t = unsafe { &mut *t };
        t.timestamp = double(7, stamp);
        t.activity = counters.map(|s| double(7, s));
        t.mem_clock = double(0, 1200.);
        0
    }
    let mut input = (10., [3., 2., 1.]);
    let handle = (&raw mut input).cast();
    let mut d = Diagnostics::default();
    let before = sample_sources(handle, Some(counters), None, &mut d).unwrap();
    assert!(d.get("gpu-activity").is_none());
    assert_eq!(d.get("gpu-mem-clock").unwrap().series.value, Some(1200.));
    input = (12., [4.5, 1., 1.]);
    let mut next = sample_sources((&raw mut input).cast(), Some(counters), None, &mut d).unwrap();
    next.publish_since(&before, &mut d);
    assert_eq!(d.get("gpu-activity").unwrap().series.value, Some(75.));
    assert_eq!(d.get("gpu-media-activity").unwrap().series.value, Some(0.));
    assert!(d.get("gpu-render-activity").is_none());

    d.sensors.clear();
    next.timestamp = before.timestamp;
    next.publish_since(&before, &mut d);
    next.timestamp += 1.;
    next.layout.0 = 5;
    next.publish_since(&before, &mut d);
    next.layout = before.layout;
    next.device = 0;
    next.publish_since(&before, &mut d);
    next.device = before.device;
    next.at += Duration::from_secs(11);
    next.publish_since(&before, &mut d);
    assert!(d.sensors.is_empty());
    assert!(double(6, 1.5).seconds().is_none());
}
#[test]
fn physical_device_selection_uses_luid_vendor_and_class_not_array_order() {
    struct Mock {
        luid: u64,
        kind: u32,
        vendor: u32,
    }
    unsafe extern "C" fn enumerate(api: Handle, n: *mut u32, out: *mut Handle) -> u32 {
        let rows = unsafe { &*api.cast::<Vec<Mock>>() };
        if !out.is_null() {
            if (unsafe { *n } as usize) < rows.len() {
                return 1;
            }
            for (i, r) in rows.iter().enumerate() {
                unsafe { *out.add(i) = std::ptr::from_ref(r).cast_mut().cast() };
            }
        }
        unsafe { *n = rows.len() as u32 };
        0
    }
    unsafe extern "C" fn props(h: Handle, p: *mut Device) -> u32 {
        let m = unsafe { &*h.cast::<Mock>() };
        let p = unsafe { &mut *p };
        if p.size != 320 || p.id_size != 8 || p.id.is_null() {
            return 1;
        }
        unsafe { *p.id = m.luid };
        p.kind = m.kind;
        p.vendor = m.vendor;
        0
    }
    let mut rows = vec![
        Mock {
            luid: 45,
            kind: 1,
            vendor: 0x8086,
        },
        Mock {
            luid: 42,
            kind: 1,
            vendor: 0x8086,
        },
        Mock {
            luid: 42,
            kind: 1,
            vendor: 0x1002,
        },
        Mock {
            luid: 42,
            kind: 3,
            vendor: 0x8086,
        },
    ];
    let api = (&raw mut rows).cast();
    assert_eq!(
        device(api, enumerate, props, 42),
        Some(std::ptr::from_ref(&rows[1]).cast_mut().cast())
    );
    rows.push(Mock {
        luid: 42,
        kind: 1,
        vendor: 0x8086,
    });
    assert!(device(api, enumerate, props, 42).is_none());
    assert!(device(api, enumerate, props, 101).is_none());
}
#[test]
fn failed_driver_call_never_publishes_partial_output() {
    unsafe extern "C" fn read(_: Handle, t: *mut Telemetry<0>) -> u32 {
        unsafe { (*t).die_max = double(5, 80.) };
        1
    }
    let mut d = Diagnostics::default();
    assert!(sample(null_mut(), read, &mut d).is_err());
    assert!(d.sensors.is_empty());
}
#[test]
fn compatible_legacy_reply_skips_extension_fields_and_lost_devices_are_not_retried() {
    unsafe extern "C" fn old(_: Handle, t: *mut Telemetry<5>) -> u32 {
        let t = unsafe { &mut *t };
        if t.version != 0 {
            t.die_max = double(5, 190.);
            return UNSUPPORTED_VERSION;
        }
        t.core_v = double(3, 1.025);
        t.vr_t = double(5, 65.);
        0
    }
    unsafe extern "C" fn unavailable(_: Handle, _: *mut Telemetry<0>) -> u32 {
        0x40000003
    }
    unsafe extern "C" fn unsupported(_: Handle, _: *mut Telemetry<0>) -> u32 {
        0x4000000a
    }
    let mut d = Diagnostics::default();
    sample_sources(null_mut(), Some(unavailable), Some(old), &mut d);
    assert!(d.sensors.is_empty());
    sample_sources(null_mut(), Some(unsupported), Some(old), &mut d);
    assert_eq!(d.sensors.len(), 1);
    assert_eq!(d.get("gpu-core-v").unwrap().series.value, Some(1.025));
}
