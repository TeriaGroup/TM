use super::{
    scheduler::{Event, Kind, charges, percentages},
    *,
};

fn key(pid: u32) -> ProcessKey {
    ProcessKey {
        pid,
        created_at: Some(1),
    }
}
fn thread_id(pid: u32, tid: u32, born: u64) -> ThreadId {
    ThreadId { pid, tid, born }
}
fn switch(time: u64, cpu: usize, old: u32, new: u32) -> Event {
    Event {
        time,
        kind: Kind::Switch { cpu, old, new },
    }
}

#[test]
fn migration_and_boundary_quanta_count_on_the_cpu_where_the_thread_ran() {
    let before = HashMap::from([(thread_id(17, 33, 1), Some(0))]);
    let events = vec![
        switch(80, 0, 0, 33),
        switch(120, 0, 33, 70),
        switch(120, 1, 0, 33),
        switch(160, 1, 33, 0),
        switch(180, 0, 70, 33),
        switch(210, 0, 33, 0),
        switch(210, 2, 0, 70),
    ];
    let cpus = charges(events, &before, &HashMap::from([(17, 1)]), 100, 200, 4).unwrap();
    let result = percentages(&cpus, &HashSet::from([key(17)]), 100);
    assert_eq!(result, [Some(40.), Some(40.), Some(0.), None]);
}
#[test]
fn new_group_threads_and_reused_tids_do_not_charge_the_previous_owner() {
    let before = HashMap::from([(thread_id(1, 11, 1), Some(0))]);
    let events = vec![
        switch(10, 0, 0, 11),
        switch(20, 0, 11, 0),
        Event {
            time: 22,
            kind: Kind::Exit { tid: 11 },
        },
        Event {
            time: 25,
            kind: Kind::Start { pid: 3, tid: 11 },
        },
        switch(30, 0, 0, 11),
        Event {
            time: 35,
            kind: Kind::Start { pid: 2, tid: 22 },
        },
        switch(50, 0, 11, 22),
        switch(80, 0, 22, 0),
        switch(30, 1, 0, 11),
        switch(60, 1, 44, 0),
    ];
    let cpus = charges(
        events,
        &before,
        &HashMap::from([(1, 1), (2, 1), (3, 1)]),
        10,
        110,
        2,
    )
    .unwrap();
    assert_eq!(
        percentages(&cpus, &HashSet::from([key(1), key(2)]), 100),
        [Some(40.), None]
    );
}
#[test]
fn thread_cpu_time_is_one_cpu_percent_and_does_not_cross_lifetimes() {
    let a = thread_id(1, 2, 8);
    let b = thread_id(1, 3, 9);
    let before = HashMap::from([(a, Some(4_000_000)), (b, Some(15))]);
    let after = HashMap::from([
        (a, Some(9_000_000)),
        (thread_id(1, 3, 102), Some(2_000_000)),
        (thread_id(1, 4, 7), Some(500_000)),
        (thread_id(1, 5, 103), Some(0)),
    ]);
    let rows = thread_loads(&before, after, 100, Duration::from_secs(1));
    assert_eq!(
        rows.iter().map(|r| (r.tid, r.percent)).collect::<Vec<_>>(),
        [(2, Some(50.)), (3, Some(20.)), (5, Some(0.)), (4, None)]
    );
}
#[test]
#[ignore = "samples a real busy thread for one second; kernel trace availability depends on privileges"]
fn live_busy_thread_reports_cpu_without_requiring_a_kernel_logger() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentThreadId, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    let pid = std::process::id();
    let h = crate::open_process(pid, PROCESS_QUERY_LIMITED_INFORMATION).unwrap();
    let key = ProcessKey {
        pid,
        created_at: Some(crate::process_times(&h).unwrap().created_at),
    };
    let busy = Arc::new(AtomicBool::new(true));
    let flag = busy.clone();
    let (tx, rx) = mpsc::channel();
    let worker = thread::spawn(move || {
        tx.send(unsafe { GetCurrentThreadId() }).unwrap();
        while flag.load(Ordering::Relaxed) {
            std::hint::spin_loop();
        }
    });
    let tid = rx.recv().unwrap();
    let sample = measure(&[key]);
    busy.store(false, Ordering::Relaxed);
    worker.join().unwrap();
    let sample = sample.unwrap();
    let pct = sample
        .threads
        .iter()
        .find(|r| r.tid == tid)
        .unwrap()
        .percent
        .unwrap();
    eprintln!(
        "PID {pid}, busy TID {tid}: {pct:.1}% in {:.2}s; CPU map: {:?}",
        sample.seconds, sample.processors
    );
    assert!(pct > 0.0 && pct <= 100.);
    if let Ok(cpus) = sample.processors {
        assert_eq!(cpus.len(), crate::logical_cpus() as usize);
        assert!(cpus.iter().flatten().any(|&p| p > 0.0));
    }
}
