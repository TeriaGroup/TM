use super::*;
use crate::shell::{rows::TableState, test_record};

#[test]
fn population_statistics_use_processes_not_collapsed_family_rows_or_zero_filled_gaps() {
    let mut rs = [
        test_record(101, 1, 0),
        test_record(102, 2, 101),
        test_record(103, 3, 101),
        test_record(104, 4, 0),
        test_record(105, 5, 0),
    ];
    for (i, r) in rs.iter_mut().enumerate() {
        r.user = ["Мир", "МИР", "Мир", "", "другая"][i].into();
        r.memory = [Some(10), Some(30), None, None, Some(60)][i];
    }
    let l = TableState::new(false).list(&rs, "", false);
    assert_eq!(l.entries.len(), 3);
    let (groups, total) = buckets(&rs, &l.source, Dimension::User, Metric::Ram);
    assert_eq!(total, 100.);
    let g = groups.iter().find(|g| g.search == "мир").unwrap();
    for (stat, n) in [
        (Stat::Count, 3.),
        (Stat::Missing, 1.),
        (Stat::Coverage, 200. / 3.),
        (Stat::Sum, 40.),
        (Stat::Min, 10.),
        (Stat::Max, 30.),
        (Stat::Mean, 20.),
        (Stat::Median, 20.),
        (Stat::P90, 30.),
        (Stat::Spread, 20.),
        (Stat::Share, 40.),
    ] {
        assert!((g.value(stat, total).unwrap() - n).abs() < 1e-8);
    }
    let missing = groups.iter().find(|g| g.name.is_none()).unwrap();
    assert_eq!(missing.value(Stat::Mean, total), None);
    for &dim in Dimension::ALL {
        let (v, n) = buckets(&rs, &l.source, dim, Metric::Ram);
        assert_eq!(n, 100.);
        assert_eq!(v.iter().map(|g| g.count).sum::<usize>(), 5);
    }
}
