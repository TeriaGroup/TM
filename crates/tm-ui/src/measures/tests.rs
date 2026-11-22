use super::*;
use crate::shell::test_record;
use tm_windows::details::activity::Rates;

#[test]
fn units_preserve_large_integer_counts_and_reject_cross_dimension_bounds() {
    for (scale, raw, n) in [
        (Scale::Bytes, "1,5гиб", 1610612736.),
        (Scale::Bytes, "2mb", 2e6),
        (Scale::Bytes, "2", 2097152.),
        (Scale::Rate, "1mib/s", 1048576.),
        (Scale::Rate, "2кб/с", 2000.),
        (Scale::Time, "1.25min", 750000000.),
        (Scale::Seconds, "250ms", 0.25),
        (Scale::BytesPerOp, "4kib", 4096.),
        (Scale::Ops, "10iops", 10.),
        (Scale::Percent, "0%", 0.),
    ] {
        assert_eq!(scale.parse(raw).map(Number::value), Some(n), "{raw}");
    }
    assert_eq!(
        Scale::Bytes.parse("18446744073709551615b"),
        Some(Number::Integer(u64::MAX))
    );
    for (s, q) in [
        (Scale::Count, "2%"),
        (Scale::Bytes, "1/s"),
        (Scale::Rate, "1gib"),
        (Scale::Time, "4kb"),
        (Scale::Percent, "NaN"),
        (Scale::Count, "-1"),
        (Scale::Rate, "2/s"),
    ] {
        assert_eq!(s.parse(q), None, "{q}");
    }
}
#[test]
fn derived_counters_keep_distinct_windows_sources_and_do_not_invent_ratios() {
    let mut r = test_record(240, 1, 0);
    r.threads = 4;
    r.handles = Some(20);
    r.memory = Some(600);
    r.extra.working_set = Some(1000);
    r.activity.disk = Some(Rates {
        read: 100.,
        write: 300.,
        iops: 10.,
    });
    r.activity.io = Some(Rates {
        read: 1600.,
        write: 400.,
        iops: 5.,
    });
    let gpu = &mut std::sync::Arc::make_mut(&mut r.graphics).gpu;
    gpu.dedicated = Some(300);
    gpu.shared = Some(100);
    for (metric, n) in [
        (Metric::AvgDisk, 40.),
        (Metric::AvgIo, 400.),
        (Metric::PrivateShare, 60.),
        (Metric::Nonprivate, 400.),
        (Metric::HandlesThread, 5.),
        (Metric::RamThread, 150.),
        (Metric::DiskWritePart, 75.),
        (Metric::IoWritePart, 20.),
        (Metric::TotalGpu, 400.),
        (Metric::SharedPart, 25.),
    ] {
        assert_eq!(
            metric.read(&r).map(Number::value),
            Some(n),
            "{}",
            metric.key()
        );
    }
    r.activity.disk = Some(Rates::default());
    r.threads = 0;
    r.extra.working_set = Some(0);
    for m in [
        Metric::AvgDisk,
        Metric::DiskWritePart,
        Metric::HandlesThread,
        Metric::RamThread,
        Metric::Nonprivate,
        Metric::PrivateShare,
    ] {
        assert_eq!(m.read(&r), None);
    }
    for (i, &m) in Metric::ALL.iter().enumerate() {
        assert_eq!(Metric::find(m.key()), Some(m));
        assert_eq!(m as usize, i);
    }
}
