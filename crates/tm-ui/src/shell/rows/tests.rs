use super::*;

pub(crate) fn record(pid: u32, start: u64, parent: u32) -> Record {
    Record {
        observed_only: false,
        activity: Default::default(),
        key: ProcessKey {
            pid,
            created_at: Some(start),
        },
        parent,
        name: "browser.exe".into(),
        display_name: "Браузер".into(),
        path: Some("C:\\Browser\\browser.exe".into()),
        group: Group::App,
        user: String::new(),
        session: 1,
        threads: 1,
        handles: None,
        cpu: Some(pid as f64),
        memory: Some(pid as u64),
        disk_bps: None,
        disk_delta: None,
        network_bps: None,
        efficiency: None,
        priority: None,
        description: String::new(),
        sample_seconds: None,
        extra: Default::default(),
        graphics: Default::default(),
        publisher: "Издатель".into(),
        cpu_ticks: None,
    }
}

fn pids(list: Listing, records: &[Record]) -> Vec<u32> {
    list.entries
        .into_iter()
        .filter_map(|e| {
            if let Entry::Process { index, .. } = e {
                Some(records[index].key.pid)
            } else {
                None
            }
        })
        .collect()
}
#[test]
fn disk_group_keeps_measured_siblings_and_never_counts_logical_io_as_disk() {
    let mut r = [record(410, 10, 0), record(411, 20, 410), record(600, 30, 0)];
    r[0].activity.disk = Some(Rates {
        read: 2048.,
        write: 3072.,
        iops: 7.,
    });
    r[0].activity.source = DiskSource::System;
    r[1].activity.io = Some(Rates {
        read: 123_456_789.,
        write: 42.,
        iops: 3000.,
    });
    r[1].memory = None;
    let mut t = TableState::new(false);
    t.sort_by(Field::Disk);
    let l = t.list(&r, "", false);
    let u = displayed_usage(&l, r[0].key);
    assert_eq!(l.position(r[0].key), Some(0));
    assert_eq!(cell(Field::Disk, &r[0], u, false), "5,0 КиБ/с*");
    assert_eq!(u.value(Field::DiskIops), Some(7.));
    assert_eq!(u.value(Field::IoRead), Some(123_456_789.));
    assert_eq!(u.value(Field::Memory), Some(410.));
    assert!(u.partial(Field::Memory));
    assert_eq!(displayed_usage(&l, r[2].key).value(Field::Disk), None);
}
#[test]
fn idle_is_identifiable_in_details_and_observed_only_rows_cannot_target_control() {
    let mut sys = record(201, 100, 0);
    sys.observed_only = true;
    sys.path = None;
    let rows = [record(0, 1, 0), sys];
    assert_eq!(TableState::new(false).list(&rows, "", false).matched, 1);
    assert_eq!(TableState::new(true).list(&rows, "", true).matched, 2);
    assert_eq!(
        cell(
            Field::Status,
            &rows[1],
            &Usage::from_record(&rows[1]),
            false
        ),
        "Только чтение"
    );
}

#[test]
fn family_expands_to_unique_instances_and_collapsed_cpu_is_sum() {
    let records = [record(9, 120, 8), record(8, 110, 7), record(7, 100, 4)];
    let mut state = TableState::new(false);
    state.grouped = true;
    state.sort = Field::Name;
    state.descending = false;
    let listing = state.list(&records, "", false);
    assert_eq!(listing.matched, 3);
    assert!(
        matches!(listing.entries.as_slice(),[Entry::Section(0,1),Entry::Process{index:2,count:3,usage,..}] if usage.value(Field::Cpu)==Some(24.0))
    );
    state.toggle_family(records[2].key);
    let listing = state.list(&records, "", false);
    assert!(
        matches!(&listing.entries[1],Entry::Process{index:2,usage,..} if usage.value(Field::Cpu)==Some(7.0))
    );
    assert_eq!(pids(listing, &records), [7, 8, 9]);
}

#[test]
fn reused_parent_and_independent_launch_are_separate_roots() {
    let records = [record(8, 80, 7), record(7, 100, 4), record(9, 120, 4)];
    assert_eq!(
        pids(TableState::new(false).list(&records, "", false), &records),
        [9, 8, 7]
    );
}

#[test]
fn process_branch_crosses_images_and_filters_after_resolving_live_ancestors() {
    // A selected middle node, its descendant first in the snapshot, and an unrelated
    // copy of that descendant's executable. PID 31 predates its purported parent.
    let mut rs = vec![
        record(52, 60, 41),
        record(25, 20, 10),
        record(41, 40, 25),
        record(10, 10, 0),
        record(71, 70, 10),
        record(31, 15, 25),
        record(81, 80, 25),
    ];
    for i in [0, 4] {
        rs[i].name = "renderer.exe".into();
        rs[i].path = Some(r"C:\Workers\renderer.exe".into());
    }
    rs[2].path = None; // Known identity, unavailable executable path.
    rs[6].key.created_at = None;
    let mut t = TableState::new(true);
    t.set_branch(Some(&rs[1]));
    let l = t.listing(&rs, 1, "", true);
    assert_eq!((l.matched, l.total), (3, 3));
    for i in [0, 1, 2] {
        assert!(l.position(rs[i].key).is_some());
    }
    t.sort_by(Field::Memory);
    let l = t.listing(&rs, 1, "name:renderer", true);
    assert_eq!((l.matched, l.total, l.position(rs[0].key)), (1, 3, Some(0)));
    rs.reverse();
    rs.push(record(91, 90, 52));
    let l = t.listing(&rs, 2, "", true);
    assert_eq!(
        (l.matched, l.total, l.position(rs.last().unwrap().key)),
        (4, 4, Some(0))
    );
    rs.iter_mut()
        .find(|r| r.key.pid == 25)
        .unwrap()
        .key
        .created_at = Some(85);
    let l = t.listing(&rs, 3, "", true);
    assert_eq!(
        (l.matched, l.total),
        (0, 0),
        "a reused root PID must not adopt a branch"
    );
}

#[test]
fn a_filtered_expanded_family_keeps_snapshot_indices_for_inspection() {
    let mut rs = [
        record(63, 60, 42),
        record(1, 1, 0),
        record(42, 40, 20),
        record(99, 90, 0),
        record(20, 20, 0),
    ];
    rs[1].publisher = "Другой".into();
    rs[3].publisher = "Другой".into();
    let mut t = TableState::new(false);
    t.toggle_family(rs[4].key);
    let l = t.listing(&rs, 1, "publisher:издатель", false);
    assert_eq!((l.total, l.matched), (5, 3));
    assert_eq!(l.families[&4].value(Field::Memory), Some(125.));
    assert_eq!(l.family_keys[&4], [rs[4].key, rs[2].key, rs[0].key]);
    assert_eq!(
        displayed_usage(&l, rs[4].key).value(Field::Memory),
        Some(20.)
    );
    assert_eq!(
        displayed_usage(&l, rs[0].key).value(Field::Memory),
        Some(63.)
    );
    let disconnected = t.listing(&rs, 1, "publisher:издатель -pid:42", false);
    assert!(disconnected.families.is_empty());
    assert_eq!(disconnected.matched, 2);
}

#[test]
fn filters_include_publisher_and_pid_and_unknown_metrics_always_sort_last() {
    let mut records = [record(10, 10, 0), record(2, 20, 0), record(1, 30, 0)];
    records[2].cpu = None;
    records[0].publisher = "Другой".into();
    let mut state = TableState::new(true);
    assert_eq!(pids(state.list(&records, "ДРУГОЙ", true), &records), [10]);
    assert_eq!(pids(state.list(&records, "10", true), &records), [10]);
    state.sort_by(Field::Cpu);
    assert_eq!(pids(state.list(&records, "", true), &records), [10, 2, 1]);
    state.sort_by(Field::Cpu);
    assert_eq!(pids(state.list(&records, "", true), &records), [2, 10, 1]);
}

#[test]
fn display_values_convert_units_and_preserve_missing_metrics() {
    let mut r = record(2, 20, 0);
    r.network_bps = Some(1_250_000.0);
    r.cpu_ticks = Some(3_661 * 10_000_000);
    let u = Usage::from_record(&r);
    assert_eq!(cell(Field::Network, &r, &u, false), "10,0 Мбит/с");
    assert_eq!(cell(Field::CpuTime, &r, &u, true), "01:01:01");
    assert_eq!(cell(Field::Disk, &r, &u, true), "—");
}

#[test]
fn accelerator_and_extended_fields_order_available_values_and_filter_engine_name() {
    let mut records = [record(40, 100, 0), record(41, 110, 0), record(42, 120, 0)];
    Arc::make_mut(&mut records[0].graphics).gpu.engine = Some("GPU 0 · 3D".into());
    Arc::make_mut(&mut records[0].graphics).gpu.percent = Some(1.2);
    Arc::make_mut(&mut records[1].graphics).gpu.percent = Some(20.);
    records[0].extra.working_set = Some(999);
    records[1].extra.working_set = Some(10);
    let mut table = TableState::new(true);
    assert_eq!(pids(table.list(&records, "3d", true), &records), [40]);
    table.sort_by(Field::Gpu);
    assert_eq!(pids(table.list(&records, "", true), &records), [41, 40, 42]);
    let total_working_set = Field::Extra(20);
    table.sort_by(total_working_set);
    assert_eq!(pids(table.list(&records, "", true), &records), [41, 40, 42]);
    table.sort_by(total_working_set);
    assert_eq!(pids(table.list(&records, "", true), &records), [40, 41, 42]);
}

#[test]
fn shared_listing_survives_repaints_and_rebuilds_for_each_view_change() {
    use std::rc::Rc;
    let mut records = [record(10, 100, 0), record(11, 110, 10), record(12, 120, 0)];
    let mut state = TableState::new(false);
    let first = state.listing(&records, 1, "", false);
    assert!(Rc::ptr_eq(&first, &state.listing(&records, 1, "", false)));
    assert!(first.position(records[1].key).is_none());

    state.toggle_family(records[0].key);
    let expanded = state.listing(&records, 1, "", false);
    assert!(!Rc::ptr_eq(&first, &expanded));
    assert!(expanded.position(records[1].key).is_some());
    state.sort_by(Field::Cpu);
    let sorted = state.listing(&records, 1, "", false);
    assert!(!Rc::ptr_eq(&expanded, &sorted));
    assert_ne!(
        expanded.position(records[2].key),
        sorted.position(records[2].key)
    );

    let filtered = state.listing(&records, 1, "12", false);
    assert_eq!(filtered.position(records[2].key), Some(0));
    assert_eq!(filtered.entries.len(), 1);
    state.grouped = true;
    let grouped = state.listing(&records, 1, "12", false);
    assert_eq!(grouped.position(records[2].key), Some(1));
    state.toggle_section(0, "12");
    assert_eq!(
        state
            .listing(&records, 1, "12", false)
            .position(records[2].key),
        None
    );

    state.grouped = false;
    let old = records[2].key;
    records[2].key.created_at = Some(999);
    let refreshed = state.listing(&records, 2, "12", false);
    assert_eq!(refreshed.position(old), None);
    assert_eq!(refreshed.position(records[2].key), Some(0));
    assert!(Rc::ptr_eq(
        &refreshed,
        &state.listing(&records, 2, "12", false)
    ));
}

fn displayed_usage(list: &Listing, key: ProcessKey) -> &Usage {
    let position = list.position(key).expect("visible process");
    let Entry::Process { usage, .. } = &list.entries[position] else {
        unreachable!()
    };
    usage
}
#[test]
fn app_gpu_sorts_by_busiest_combined_engine_and_keeps_measured_children() {
    use tm_windows::performance::graphics::{DeviceInfo, DeviceUsage, Engine, Slot};
    let device = Arc::new(DeviceInfo {
        slot: Slot::Gpu(0),
        model: "A".into(),
        dedicated_capacity: Some(8 << 30),
        shared_capacity: None,
    });
    let sample = |engines: &[(u32, &str, f32)], mib: u64| {
        Arc::new(ProcessAccelerators::from_devices([DeviceUsage {
            memory_source: Default::default(),
            pdh_dedicated: None,
            info: Arc::clone(&device),
            dedicated: Some(mib << 20),
            shared: Some(0),
            corrected: false,
            rejected: false,
            engines: engines
                .iter()
                .map(|&(i, name, percent)| {
                    (
                        (0, i),
                        Engine {
                            name: name.into(),
                            percent,
                        },
                    )
                })
                .collect(),
        }]))
    };
    let mut rows = [
        record(7, 10, 0),
        record(8, 20, 7),
        record(9, 30, 7),
        record(10, 40, 0),
    ];
    rows[0].graphics = sample(&[(0, "3D", 20.), (2, "Copy", 41.)], 128);
    rows[1].graphics = sample(&[(0, "3D", 31.), (3, "Copy", 18.)], 256);
    // PID 9 has no counters. PID 10 is an independent launch using the same exe.
    rows[3].graphics = sample(&[(0, "3D", 46.)], 8);
    let mut table = TableState::new(false);
    table.sort_by(Field::Gpu);
    let list = table.list(&rows, "", false);
    let u = displayed_usage(&list, rows[0].key);
    assert_eq!(list.position(rows[0].key), Some(0));
    assert_eq!(u.members, 3);
    assert_eq!(cell(Field::Gpu, &rows[0], u, false), "51,0 %*");
    assert_eq!(cell(Field::GpuEngine, &rows[0], u, false), "GPU 0 · 3D*");
    assert_eq!(cell(Field::GpuDedicated, &rows[0], u, false), "384,0 МиБ*");
    assert_eq!(cell(Field::GpuShared, &rows[0], u, false), "0 Б*");
    assert_eq!(u.graphics.gpu.reporting_processes, [2; 3]);
    assert_eq!(list.process_vram_label(), "392,0 МиБ*");
    assert_eq!((list.vram_reported, list.matched), (3, 4));
    table.toggle_family(rows[0].key);
    let expanded = table.list(&rows, "", false);
    assert_eq!(expanded.process_vram_label(), list.process_vram_label());
    assert_eq!(
        displayed_usage(&expanded, rows[0].key).value(Field::Gpu),
        Some(41.)
    );
    assert_eq!(
        displayed_usage(&expanded, rows[1].key).value(Field::GpuDedicated),
        Some((256 << 20) as f64)
    );
    assert_eq!(
        displayed_usage(&expanded, rows[2].key).value(Field::GpuDedicated),
        None
    );
    assert_eq!(
        table.list(&rows, "8", false).process_vram_label(),
        "256,0 МиБ"
    );
    assert_eq!(table.list(&rows, "9", false).process_vram_label(), "—");
    assert_eq!(table.list(&rows, "999999", false).process_vram_label(), "—");
    rows[1].graphics = sample(&[], 0);
    assert_eq!(table.list(&rows, "8", false).process_vram_label(), "0 Б");
    Arc::make_mut(&mut rows[1].graphics).gpu.partial[1] = true;
    assert_eq!(table.list(&rows, "8", false).process_vram_label(), "0 Б*");
}

#[test]
fn child_efficiency_is_reported_for_the_collapsed_and_expanded_family() {
    // Query order deliberately puts a nested child before its parent and root.
    let mut records = [
        record(103, 300, 102),
        record(101, 100, 0),
        record(102, 200, 101),
        record(100, 120, 0),
    ];
    records[0].efficiency = Some(true);
    records[1].efficiency = Some(false);
    records[2].efficiency = Some(false);
    records[3].efficiency = Some(false);
    let root = &records[1];
    let mut state = TableState::new(false);
    state.sort = Field::Status;
    state.descending = true;
    let collapsed = state.listing(&records, 1, "", false);
    assert_eq!(
        cell(
            Field::Status,
            root,
            displayed_usage(&collapsed, root.key),
            false
        ),
        "Режим эффективности в группе"
    );
    assert_eq!(collapsed.position(root.key), Some(0));
    assert_eq!(root.efficiency, Some(false));

    state.grouped = true;
    state.toggle_family(root.key);
    let expanded = state.listing(&records, 1, "", false);
    assert_eq!(
        cell(
            Field::Status,
            root,
            displayed_usage(&expanded, root.key),
            false
        ),
        "Режим эффективности в группе"
    );
    assert_eq!(
        cell(
            Field::Status,
            &records[0],
            displayed_usage(&expanded, records[0].key),
            false
        ),
        "Режим эффективности"
    );
    assert!(
        cell(
            Field::Status,
            &records[2],
            displayed_usage(&expanded, records[2].key),
            false
        )
        .is_empty()
    );
    let details = TableState::new(true).list(&records, "", true);
    assert!(
        cell(
            Field::Status,
            root,
            displayed_usage(&details, root.key),
            true
        )
        .is_empty()
    );
    assert_eq!(
        cell(
            Field::Status,
            &records[0],
            displayed_usage(&details, records[0].key),
            true
        ),
        "Режим эффективности"
    );
}

#[test]
fn missing_measurements_and_filters_do_not_infer_efficiency() {
    use EfficiencyStatus::*;
    let mut records = [
        record(501, 100, 0),
        record(502, 200, 501),
        record(503, 300, 501),
    ];
    records[0].efficiency = Some(false);
    records[1].efficiency = None;
    records[2].efficiency = Some(true);
    let root = records[0].key;
    let mut table = TableState::new(false);
    let status = |listing: &Listing, key| displayed_usage(listing, key).status;

    assert_eq!(
        status(&table.listing(&records, 1, "", false), root),
        GroupMember
    );
    assert_eq!(status(&table.listing(&records, 1, "501", false), root), Off);
    assert_eq!(
        status(&table.listing(&records, 1, "502", false), records[1].key),
        Unknown
    );
    assert_eq!(
        status(&table.listing(&records, 1, "503", false), records[2].key),
        Process
    );

    records[2].efficiency = Some(false);
    assert_eq!(
        status(&table.listing(&records, 2, "", false), root).active(),
        None
    );
    records[1].efficiency = Some(false);
    assert_eq!(status(&table.listing(&records, 3, "", false), root), Off);
    records[0].efficiency = Some(true);
    records[2].efficiency = None;
    assert_eq!(
        status(&table.listing(&records, 4, "", false), root),
        Process
    );
    records[0].efficiency = None;
    records[1].efficiency = Some(true);
    assert_eq!(
        status(&table.listing(&records, 5, "", false), root),
        GroupMember
    );

    // Reusing the old parent's PID cannot attach the old child to the new root.
    records[0].key.created_at = Some(400);
    let listing = table.listing(&records, 6, "", false);
    assert!(listing.position(root).is_none());
    assert_eq!(status(&listing, records[0].key), Unknown);
    assert_eq!(status(&listing, records[1].key), Process);
}

#[test]
fn status_sorts_by_visible_activity_and_unknowns_always_follow_known_values() {
    let mut records = [
        record(11, 110, 10),
        record(10, 100, 0),
        record(9, 90, 0),
        record(8, 80, 0),
    ];
    records[0].efficiency = Some(true);
    records[1].efficiency = Some(false);
    records[2].efficiency = Some(false);
    records[3].efficiency = None;
    let mut table = TableState::new(false);
    table.sort_by(Field::Status);
    assert_eq!(pids(table.list(&records, "", false), &records), [9, 10, 8]);
    table.sort_by(Field::Status);
    assert_eq!(pids(table.list(&records, "", false), &records), [10, 9, 8]);
    assert_eq!(
        pids(table.list(&records, "", true), &records),
        [11, 9, 10, 8]
    );
}
