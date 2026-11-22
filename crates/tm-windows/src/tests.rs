use super::*;
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

#[test]
fn reads_current_process_metrics() {
    let current = processes()
        .unwrap()
        .into_iter()
        .find(|proc| proc.key.pid == std::process::id())
        .unwrap();
    assert!(current.key.created_at.unwrap() > 0);
    assert!(current.cpu_ticks.is_some());
    assert!(current.memory_bytes.unwrap() > 0);
    assert!(!current.name.is_empty());
    assert!(logical_cpus() > 0);
}

struct TestChild(Child);

impl Drop for TestChild {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

const CHILD_MODE: &str = "TM_WINDOWS_TEST_CHILD";

fn spawn_test_child() -> TestChild {
    TestChild(
        Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "tests::terminates_only_the_observed_instance_of_our_child",
            ])
            .env(CHILD_MODE, "1")
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    )
}

#[test]
fn efficiency_round_trip_preserves_timer_policy_and_is_visible_in_samples() {
    use windows_sys::Win32::System::Threading::*;
    let child = spawn_test_child();
    let pid = child.0.id();
    let process = open_process(
        pid,
        PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SET_INFORMATION,
    )
    .unwrap();
    let key = ProcessKey {
        pid,
        created_at: Some(process_times(&process).unwrap().created_at),
    };
    let timer = PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION;
    let mut policy = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: timer,
        StateMask: timer,
    };
    assert_ne!(
        unsafe {
            SetProcessInformation(
                process.as_raw_handle(),
                ProcessPowerThrottling,
                (&raw const policy).cast(),
                size_of_val(&policy) as u32,
            )
        },
        0
    );
    let mut collector = details::Collector::default();
    for enabled in [true, false, true] {
        details::actions::set_efficiency(key, enabled).unwrap();
        let row = collector
            .sample()
            .unwrap()
            .into_iter()
            .find(|r| r.key == key)
            .unwrap();
        assert_eq!(row.efficiency, Some(enabled));
        assert_ne!(
            unsafe {
                GetProcessInformation(
                    process.as_raw_handle(),
                    ProcessPowerThrottling,
                    (&raw mut policy).cast(),
                    size_of_val(&policy) as u32,
                )
            },
            0
        );
        assert_eq!(
            (policy.ControlMask & timer, policy.StateMask & timer),
            (timer, timer)
        );
    }
}

#[test]
fn terminates_only_the_observed_instance_of_our_child() {
    if std::env::var_os(CHILD_MODE).is_some() {
        // Disposable fixture; cap its lifetime if the outer runner is interrupted.
        std::thread::sleep(Duration::from_secs(30));
        return;
    }
    let mut child = spawn_test_child();
    // The image name can become queryable shortly after CreateProcess returns.
    let deadline = Instant::now() + Duration::from_secs(5);
    let key = loop {
        if let Some(proc) = processes()
            .unwrap()
            .into_iter()
            .find(|proc| proc.key.pid == child.0.id() && proc.key.created_at.is_some())
        {
            break proc.key;
        }
        assert!(child.0.try_wait().unwrap().is_none());
        assert!(Instant::now() < deadline, "child did not become queryable");
        std::thread::sleep(Duration::from_millis(10));
    };
    let start = key.created_at.unwrap();
    assert!(
        end_process(ProcessKey {
            created_at: None,
            ..key
        })
        .is_err()
    );
    assert!(
        end_process(ProcessKey {
            created_at: Some(start + 1),
            ..key
        })
        .is_err()
    );
    assert!(child.0.try_wait().unwrap().is_none());

    // Alter only our disposable child. Recheck the value through a new OS query.
    let process = open_process(key.pid, PROCESS_QUERY_LIMITED_INFORMATION).unwrap();
    details::actions::priority(
        key,
        windows_sys::Win32::System::Threading::BELOW_NORMAL_PRIORITY_CLASS,
    )
    .unwrap();
    assert_eq!(
        unsafe { windows_sys::Win32::System::Threading::GetPriorityClass(process.as_raw_handle()) },
        windows_sys::Win32::System::Threading::BELOW_NORMAL_PRIORITY_CLASS
    );
    match details::actions::affinity(key) {
        Ok((original, available)) => {
            assert_ne!(original & available, 0);
            details::actions::set_affinity(key, original.isolate_lowest_one()).unwrap();
            details::actions::set_affinity(key, original).unwrap();
        }
        Err(e) => assert_eq!(e.kind(), io::ErrorKind::Unsupported),
    }
    assert!(
        details::actions::end_tree(ProcessKey {
            created_at: Some(start + 1),
            ..key
        })
        .is_err()
    );
    assert!(child.0.try_wait().unwrap().is_none());
    end_process(key).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while child.0.try_wait().unwrap().is_none() {
        assert!(Instant::now() < deadline, "child did not exit");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn live_detail_samples_keep_identity_and_resolve_cpu_usage() {
    use windows_sys::Win32::System::Com::*;
    let com = unsafe { CoInitializeEx(std::ptr::null(), COINIT_MULTITHREADED as u32) };
    {
        let mut collector = details::Collector::default();
        let before_time = Instant::now();
        let before = collector.sample().unwrap();
        println!("First process snapshot {:?}", before_time.elapsed());
        let current = before
            .iter()
            .find(|r| r.key.pid == std::process::id())
            .unwrap();
        assert!(current.key.created_at.is_some() && current.path.is_some());
        assert!(current.cpu.is_none());
        std::thread::sleep(Duration::from_millis(40));
        let after_time = Instant::now();
        let after = collector.sample().unwrap();
        println!("Warm process snapshot {:?}", after_time.elapsed());
        let row = after.iter().find(|r| r.key == current.key).unwrap();
        assert!(row.cpu.is_some_and(|n| (0.0..=100.0).contains(&n)));
        assert!(
            row.memory.is_some_and(|b| b > 0)
                && row.threads > 0
                && row.handles.unwrap_or_default() > 0
        );
        assert!(
            row.extra
                .working_set
                .is_some_and(|v| v >= row.memory.unwrap())
        );
        assert!(!row.user.is_empty());
        println!(
            "Live rows {}, disk rates {}, network rates {}",
            after.len(),
            after.iter().filter(|r| r.disk_bps.is_some()).count(),
            after.iter().filter(|r| r.network_bps.is_some()).count()
        );
    }
    if com >= 0 {
        unsafe { CoUninitialize() };
    }
}
