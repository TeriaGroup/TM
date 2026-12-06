use super::*;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};

struct Build(PathBuf);
impl Drop for Build {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
struct Fixture(Child);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
impl Fixture {
    fn start(exe: &Path, name: &str, mode: &str) -> Self {
        let child = Command::new(exe)
            .args([name, mode])
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let fixture = Self(child);
        // Observe readiness without requesting an extra sample.
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let raw = unsafe {
                OpenEventW(
                    windows_sys::Win32::System::Threading::EVENT_MODIFY_STATE,
                    0,
                    wide(&format!("{name}.Refresh")).as_ptr(),
                )
            };
            if !raw.is_null() {
                drop(unsafe { OwnedHandle::from_raw_handle(raw) });
                return fixture;
            }
            assert!(
                Instant::now() < deadline,
                "test publisher did not open its refresh event"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    fn stop(mut self) {
        self.0.stdin.take().unwrap().write_all(b"\n").unwrap();
        assert!(self.0.wait().unwrap().success());
    }
}
fn cards() -> [Resource; 2] {
    [1, 2].map(|bus| {
        let mut r = Resource::new(format!("luid-{bus}"), "", "Same model", Kind::Gpu);
        r.diagnostics.vendor = Some(0x10de);
        r.diagnostics.pnp = Some(format!(r"pci\fixture-{bus}"));
        r
    })
}
fn check_periodic_without_general(exe: &Path, base: &str) {
    let fixture = Fixture::start(exe, &format!("{base}.Hotspot"), "new");
    // No general publication. Normal monitoring must drive the dedicated
    // endpoint by itself, before any explicit check is requested.
    let mut reader = Reader::default();
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        let mut rs = cards();
        reader.service_publications(&mut rs, base, true);
        if let Some(s) = rs[0].diagnostics.get("gpu-hotspot")
            && s.series.value == Some(60.5)
        {
            assert_eq!(s.source, "TM · NVIDIA / PawnIO");
            assert!(rs[1].diagnostics.get("gpu-hotspot").is_none());
            break;
        }
        assert!(Instant::now() < deadline, "no periodic hotspot reading");
        std::thread::sleep(Duration::from_millis(50));
    }
    fixture.stop();
}
#[test]
fn csharp_publisher_to_rust_readout_rejects_old_samples_and_never_substitutes_another_channel() {
    let pid = std::process::id();
    let dir = Build(std::env::temp_dir().join(format!("tm-hotspot-{pid}-{}", now())));
    fs::create_dir(&dir.0).unwrap();
    let exe = dir.0.join("fixture.exe");
    let hw = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap()
        .join("hardware");
    let compiler = PathBuf::from(std::env::var_os("WINDIR").unwrap())
        .join(r"Microsoft.NET\Framework64\v4.0.30319\csc.exe");
    let output = Command::new(compiler)
        .args([
            "/nologo",
            "/warn:0",
            "/platform:x64",
            "/r:System.Web.Extensions.dll",
        ])
        .arg(format!("/out:{}", exe.display()))
        .args(
            [
                "SensorWire.cs",
                "SensorEndpoint.cs",
                "NvidiaModule.cs",
                "PawnSensorModule.cs",
                "NvidiaThermals.cs",
                r"tests\HotspotFixture.cs",
            ]
            .map(|f| hw.join(f)),
        )
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    let base = format!(r"Local\TM.Hotspot.Contract.{pid}");
    assert!(matches!(
        fresh_service(&base, Duration::from_millis(30), false),
        Err(DieState::Offline)
    ));
    check_periodic_without_general(&exe, &base);
    for (mode, suffix) in [("new", ".Hotspot"), ("legacy", "")] {
        let name = format!("{base}{suffix}");
        let fixture = Fixture::start(&exe, &name, mode);
        let f = fresh_service(&base, Duration::from_secs(4), false).expect("fresh measurement");
        let mut resources = cards();
        Reader::default().service_frame(&mut resources, f, now());
        let a = &resources[0].diagnostics;
        let b = &resources[1].diagnostics;
        assert_eq!(a.get("gpu-hotspot").unwrap().series.value, Some(60.5)); // old publication was 99 °C
        assert_eq!(a.get("gpu-die-max").unwrap().series.value, Some(64.25));
        assert!(b.get("gpu-hotspot").is_none());
        assert_eq!(b.get("gpu-die-max").unwrap().series.value, Some(64.25));
        fixture.stop();
    }
    let fixture = Fixture::start(&exe, &format!("{base}.Hotspot"), "stall");
    assert!(matches!(
        fresh_service(&base, Duration::from_millis(120), false),
        Err(DieState::Timeout)
    ));
    fixture.stop();
    let name = format!("{base}.Cpu");
    let fixture = Fixture::start(&exe, &name, "cpu");
    let pid = fixture.0.id();
    let h = crate::open_process(
        pid,
        windows_sys::Win32::System::Threading::PROCESS_QUERY_LIMITED_INFORMATION,
    )
    .unwrap();
    let key = tm_core::ProcessKey {
        pid,
        created_at: Some(crate::process_times(&h).unwrap().created_at),
    };
    let sample = crate::details::cpu_load::measure_from(&[key], &name).unwrap();
    assert_eq!(sample.processors.unwrap()[0], Some(37.5));
    assert!(sample.threads.iter().all(|t| t.pid == pid));
    fixture.stop();
    check_process_network(&exe, &format!("{base}.Network"));
}

fn check_process_network(exe: &Path, name: &str) {
    for (mode, expected) in [("network-stale", None), ("network", Some(65536.))] {
        let fixture = Fixture::start(exe, name, mode);
        let pid = fixture.0.id();
        let mut collector = crate::details::Collector::default();
        // Keep the process alive for a full interval before requesting a measurement.
        std::thread::sleep(Duration::from_millis(1150));
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut received = false;
        loop {
            let rows = collector.sample_with_network_endpoint(name).unwrap();
            let fixture = rows.iter().find(|r| r.key.pid == pid).unwrap();
            if expected.is_some() && fixture.network_bps == expected {
                assert!(fixture.activity.network_trace);
                received = true;
                break;
            }
            assert!(fixture.network_bps.is_none());
            if Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(40));
        }
        assert_eq!(received, expected.is_some());
        fixture.stop();
    }
}
