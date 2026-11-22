//! The two workers report the logical CPU they actually execute on. Only our child is modified.
use super::*;
use std::{
    io::{BufRead, BufReader, Write},
    os::windows::process::CommandExt,
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::Duration,
};
use windows_sys::Win32::System::Kernel::PROCESSOR_NUMBER;

const MODE: &str = "TM_AFFINITY_TEST_CHILD";
const TEST: &str =
    "details::affinity::live_test::pins_one_thread_or_the_whole_child_and_rejects_expired_targets";
const LIMIT: Duration = Duration::from_secs(10);

fn notice(s: &str) {
    let mut out = io::stdout().lock();
    writeln!(out, "\nTM-CPU {s}").unwrap();
    out.flush().unwrap();
}
struct Probe {
    tx: Sender<()>,
    cpu: Receiver<PROCESSOR_NUMBER>,
    handle: thread::JoinHandle<()>,
}
fn worker(name: &str) -> (u32, Probe) {
    let (tx, rx) = mpsc::channel();
    let (id, ready) = mpsc::channel();
    let (send, cpu) = mpsc::channel();
    let handle = thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            id.send(unsafe { GetCurrentThreadId() }).unwrap();
            while rx.recv_timeout(Duration::from_secs(30)).is_ok() {
                let mut where_ = PROCESSOR_NUMBER::default();
                unsafe { GetCurrentProcessorNumberEx(&mut where_) };
                if send.send(where_).is_err() {
                    break;
                }
            }
        })
        .unwrap();
    (
        ready.recv_timeout(LIMIT).unwrap(),
        Probe { tx, cpu, handle },
    )
}
fn fixture() {
    let (a, one) = worker("TM affinity A");
    let (b, two) = worker("TM affinity B");
    let mut probes = [Some(one), Some(two)];
    notice(&format!("ready {a} {b}"));
    for line in io::stdin().lock().lines().map_while(Result::ok) {
        match line.as_str() {
            "sample" => {
                let mut places = vec!["sample".to_owned()];
                for p in probes.iter().flatten() {
                    p.tx.send(()).unwrap();
                    let v = p.cpu.recv_timeout(LIMIT).unwrap();
                    places.push(format!("{}:{}", v.Group, v.Number));
                }
                notice(&places.join(" "));
            }
            "retire" => {
                let p = probes[0].take().unwrap();
                drop(p.tx);
                p.handle.join().unwrap();
                notice("retired");
            }
            _ => break,
        }
    }
}
struct Fixture {
    child: Child,
    lines: Receiver<String>,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Fixture {
    fn new() -> Self {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", TEST, "--nocapture", "--test-threads=1"])
            .env(MODE, "1")
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let out = child.stdout.take().unwrap();
        let (tx, lines) = mpsc::channel();
        thread::spawn(move || {
            for l in BufReader::new(out).lines().map_while(Result::ok) {
                if let Some((_, line)) = l.split_once("TM-CPU ")
                    && tx.send(line.to_owned()).is_err()
                {
                    break;
                }
            }
        });
        Self { child, lines }
    }
    fn request(&mut self, s: &str) -> String {
        let input = self.child.stdin.as_mut().unwrap();
        writeln!(input, "{s}").unwrap();
        input.flush().unwrap();
        self.lines.recv_timeout(LIMIT).unwrap()
    }
    fn sample(&mut self) -> Vec<Binding> {
        let s = self.request("sample");
        let rest = s.strip_prefix("sample ").unwrap();
        rest.split_whitespace()
            .map(|s| {
                let (g, n) = s.split_once(':').unwrap();
                Binding {
                    group: g.parse().unwrap(),
                    mask: 1usize << n.parse::<u32>().unwrap(),
                }
            })
            .collect()
    }
}
#[test]
fn pins_one_thread_or_the_whole_child_and_rejects_expired_targets() {
    if std::env::var_os(MODE).is_some() {
        fixture();
        return;
    }
    let mut f = Fixture::new();
    let ready = f.lines.recv_timeout(LIMIT).unwrap();
    let ids: Vec<u32> = ready
        .strip_prefix("ready ")
        .unwrap()
        .split_whitespace()
        .map(|n| n.parse().unwrap())
        .collect();
    let pid = f.child.id();
    let guard = crate::open_process(pid, PROCESS_QUERY_LIMITED_INFORMATION).unwrap();
    let owner = ProcessKey {
        pid,
        created_at: Some(crate::process_times(&guard).unwrap().created_at),
    };
    let threads = list_threads(owner).unwrap();
    let find = |tid| threads.iter().find(|r| r.tid == tid).unwrap();
    let first = find(ids[0]);
    let a = first.key.unwrap();
    let b = find(ids[1]).key.unwrap();
    assert!(first.cpu_ticks.is_some() && first.current.is_some());
    assert!(first.name.is_empty() || first.name == "TM affinity A");
    let process = match inspect(Target::Process(owner)) {
        Ok(p) => Some(p),
        Err(e) if e.kind() == io::ErrorKind::Unsupported => None,
        Err(e) => panic!("{e}"),
    };
    let first = inspect(Target::Thread(a)).unwrap();
    let sibling = inspect(Target::Thread(b)).unwrap();
    let wrong_stamp = ThreadKey {
        created_at: a.created_at + 1,
        ..a
    };
    let wrong_owner = ProcessKey {
        created_at: Some(owner.created_at.unwrap() + 1),
        ..owner
    };
    let me = crate::open_process(std::process::id(), PROCESS_QUERY_LIMITED_INFORMATION).unwrap();
    let foreign_owner = ProcessKey {
        pid: std::process::id(),
        created_at: Some(crate::process_times(&me).unwrap().created_at),
    };
    assert_eq!(
        inspect(Target::Thread(ThreadKey {
            owner: foreign_owner,
            ..a
        }))
        .unwrap_err()
        .kind(),
        io::ErrorKind::NotFound
    );
    for wrong in [
        wrong_stamp,
        ThreadKey {
            owner: wrong_owner,
            ..a
        },
    ] {
        let mut stale = first.clone();
        stale.target = Target::Thread(wrong);
        assert!(apply(&stale, first.current).is_err());
    }
    assert!(
        apply(
            &first,
            Binding {
                mask: 0,
                ..first.current
            }
        )
        .is_err()
    );
    let group = first
        .groups
        .iter()
        .find(|g| g.id != first.current.group)
        .unwrap_or(first.group(first.current.group).unwrap());
    let one = Binding {
        group: group.id,
        mask: group.available.isolate_lowest_one(),
    };
    let pinned = apply(&first, one).unwrap();
    assert_eq!(pinned.current, one);
    assert_eq!(inspect(Target::Thread(b)).unwrap().current, sibling.current);
    assert_eq!(f.sample()[0], one);
    let second = inspect(Target::Thread(b)).unwrap();
    let b_available = second.group(second.current.group).unwrap().available;
    let other = b_available & !one.mask;
    let two = Binding {
        group: second.current.group,
        mask: if other == 0 { b_available } else { other }.isolate_lowest_one(),
    };
    apply(&second, two).unwrap();
    assert_eq!(f.sample(), [one, two]);
    eprintln!(
        "Child {pid}: TID {} on group {} CPU {}, TID {} on group {} CPU {}",
        a.tid,
        one.group,
        one.mask.trailing_zeros(),
        b.tid,
        two.group,
        two.mask.trailing_zeros()
    );
    if pinned.current != first.current {
        assert!(apply(&first, first.current).is_err());
    }
    if let Some(original) = process {
        let p = inspect(Target::Process(owner)).unwrap();
        assert_eq!(p.current, original.current);
        let g = p.group(p.current.group).unwrap();
        eprintln!(
            "Windows topology: group {}, {} physical cores, {} logical processors",
            g.id,
            g.cores.len(),
            g.cores.iter().map(|c| c.mask.count_ones()).sum::<u32>()
        );
        let core = g
            .cores
            .iter()
            .rev()
            .find(|c| c.mask & p.current.mask != 0)
            .unwrap();
        let whole = Binding {
            group: g.id,
            mask: core.mask & p.current.mask,
        };
        let narrowed = apply(&p, whole).unwrap();
        for v in f.sample() {
            assert_eq!(v.group, whole.group);
            assert_ne!(v.mask & whole.mask, 0);
        }
        let single = Binding {
            mask: whole.mask.isolate_lowest_one(),
            ..whole
        };
        let narrowed = apply(&narrowed, single).unwrap();
        assert_eq!(f.sample(), [single, single]);
        let restricted = inspect(Target::Thread(a)).unwrap();
        assert_eq!(
            restricted.group(single.group).unwrap().available,
            single.mask
        );
        if original.current.mask & !single.mask != 0 {
            assert!(apply(&restricted, original.current).is_err());
            assert_eq!(f.sample(), [single, single]);
        }
        eprintln!(
            "Both workers executed on group {} CPU {} after process pin; core mask {:#x}",
            single.group,
            single.mask.trailing_zeros(),
            whole.mask
        );
        assert_eq!(
            apply(&narrowed, original.current).unwrap().current,
            original.current
        );
    }
    let was = inspect(Target::Thread(a)).unwrap();
    assert_eq!(f.request("retire"), "retired");
    assert!(apply(&was, one).is_err());
    assert!(
        !list_threads(owner)
            .unwrap()
            .iter()
            .any(|r| r.key == Some(a))
    );
    assert_eq!(f.sample().len(), 1);
}
