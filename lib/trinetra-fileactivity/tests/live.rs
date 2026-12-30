//! Against the real file system, in a temporary folder.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout
)]

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, sync_channel};
use std::thread::sleep;
use std::time::{Duration, Instant};

use trinetra_fileactivity::{Config, Event, Op, Watcher};

struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let path = std::env::temp_dir().join(format!(
            "tfa-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).unwrap();
        Dir(path)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn start(folders: Vec<PathBuf>) -> (Watcher, Receiver<Event>) {
    let (sink, events) = sync_channel(10_000);
    let cfg = Config {
        folders,
        coalesce: Duration::from_millis(300),
        ..Config::default()
    };
    (Watcher::start(cfg, sink).unwrap(), events)
}

fn collect(events: &Receiver<Event>) -> Vec<Event> {
    let mut out = Vec::new();
    while let Ok(e) = events.recv_timeout(Duration::from_millis(900)) {
        out.push(e);
    }
    out
}

fn seen(out: &[Event]) -> Vec<(Op, String)> {
    out.iter()
        .map(|e| {
            let name = e.path.rsplit(['/', '\\']).next().unwrap().to_string();
            (e.op, name)
        })
        .collect()
}

#[test]
fn create_modify_rename_delete() {
    let dir = Dir::new();
    let (w, events) = start(vec![dir.0.clone()]);
    let a = dir.0.join("a.txt");
    fs::write(&a, "1").unwrap();
    let out = collect(&events);
    assert_eq!(seen(&out), [(Op::Create, "a.txt".into())]);
    assert_eq!(out[0].size, Some(1));
    assert!(!out[0].path.starts_with(r"\\?\"));

    fs::write(&a, "22").unwrap();
    assert_eq!(seen(&collect(&events)), [(Op::Modify, "a.txt".into())]);

    let b = dir.0.join("b.txt");
    fs::rename(&a, &b).unwrap();
    let out = collect(&events);
    assert_eq!(seen(&out), [(Op::Rename, "b.txt".into())]);
    assert!(out[0].from.as_deref().unwrap().ends_with("a.txt"));

    // an editor's save
    let tmp = dir.0.join("b.txt.tmp");
    fs::write(&tmp, "333").unwrap();
    fs::rename(&tmp, &b).unwrap();
    assert_eq!(seen(&collect(&events)), [(Op::Modify, "b.txt".into())]);

    fs::remove_file(&b).unwrap();
    assert_eq!(seen(&collect(&events)), [(Op::Delete, "b.txt".into())]);

    let status = w.status();
    assert_eq!((status.watching, status.events, status.lost), (1, 5, 0));
    let t = Instant::now();
    w.stop();
    assert!(t.elapsed() < Duration::from_secs(2));
}

#[test]
fn what_happened_before_watching_is_not_reported() {
    let dir = Dir::new();
    let (sub, old) = (dir.0.join("sub"), dir.0.join("old.txt"));
    fs::create_dir(&sub).unwrap();
    fs::write(&old, "1").unwrap();
    fs::write(dir.0.join("untouched.txt"), "1").unwrap();
    let (w, events) = start(vec![dir.0.clone()]);
    fs::write(sub.join("new.txt"), "1").unwrap();
    fs::write(&old, "22").unwrap();
    let mut out = seen(&collect(&events));
    out.sort_by(|a, b| a.1.cmp(&b.1));
    assert_eq!(out, [(Op::Create, "new.txt".into()), (Op::Modify, "old.txt".into())]);
    w.stop();
}

#[test]
fn excluded_sensitive_and_refused() {
    let dir = Dir::new();
    let nested = dir.0.join("sub");
    fs::create_dir_all(dir.0.join("node_modules")).unwrap();
    fs::create_dir_all(&nested).unwrap();
    let (w, events) = start(vec![
        dir.0.clone(),
        nested.clone(),
        dir.0.clone(),
        "relative".into(),
        dir.0.join("missing"),
    ]);
    fs::write(dir.0.join("node_modules").join("x.js"), "x").unwrap();
    fs::write(dir.0.join("y.tmp"), "x").unwrap();
    fs::write(nested.join("passwords.txt"), "x").unwrap();
    let out = collect(&events);
    assert_eq!(seen(&out), [(Op::Create, "[hidden].txt".into())]);
    assert!(out[0].path.contains("sub") && !out[0].path.contains("passwords"));
    let status = w.status();
    assert_eq!((status.watching, status.failed.len()), (1, 2));
    assert!(status.excluded >= 2, "{status:?}");
    w.stop();
}

#[test]
fn burst_is_delivered_or_counted() {
    let dir = Dir::new();
    let (w, events) = start(vec![dir.0.clone()]);
    let t = Instant::now();
    for i in 0..3000 {
        fs::File::create(dir.0.join(format!("f{i}.dat"))).unwrap();
    }
    let wrote = t.elapsed();
    let out = collect(&events);
    let status = w.status();
    let creates = out.iter().filter(|e| e.op == Op::Create).count() as u64;
    println!(
        "burst: wrote in {wrote:?}, delivered {}, lost {}",
        out.len(),
        status.lost
    );
    assert_eq!(status.events, out.len() as u64);
    // the system may drop some silently on Windows, so only an upper bound is certain
    assert!(creates + status.lost <= 3000 + 5);
    assert!(out.len() >= 1500, "{status:?}");
    // 2,000 at once plus what 200 a second adds while draining
    assert!(out.len() <= 2000 + 200 * (usize::try_from(wrote.as_secs()).unwrap() + 3));
    w.stop();
}

#[test]
fn removed_folder_fails_and_others_continue() {
    let (gone, kept) = (Dir::new(), Dir::new());
    let (w, events) = start(vec![gone.0.clone(), kept.0.clone()]);
    fs::remove_dir_all(&gone.0).unwrap();
    let until = Instant::now() + Duration::from_secs(4);
    while w.status().failed.is_empty() && Instant::now() < until {
        sleep(Duration::from_millis(100));
    }
    let status = w.status();
    assert_eq!((status.watching, status.failed.len()), (1, 1), "{status:?}");
    fs::write(kept.0.join("still.txt"), "x").unwrap();
    assert!(seen(&collect(&events)).contains(&(Op::Create, "still.txt".into())));
    w.stop();
}

/// `cargo test -p trinetra-fileactivity --test live cost -- --ignored --nocapture`
#[cfg(windows)]
#[test]
#[ignore = "measurement"]
fn cost() {
    fn cpu_ms() -> f64 {
        let script = format!(
            "(Get-Process -Id {}).TotalProcessorTime.TotalMilliseconds",
            std::process::id()
        );
        let out = std::process::Command::new("powershell")
            .args(["-NoProfile", "-Command", &script])
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).trim().parse().unwrap()
    }
    let dir = Dir::new();
    let write = |prefix: &str| {
        for i in 0..3000 {
            fs::File::create(dir.0.join(format!("{prefix}{i}.dat"))).unwrap();
        }
    };
    let before = cpu_ms();
    write("plain");
    sleep(Duration::from_secs(1));
    let writing = cpu_ms() - before;

    let (w, events) = start(vec![dir.0.clone()]);
    let before = cpu_ms();
    sleep(Duration::from_secs(20));
    println!("idle: {} ms CPU in 20 s", cpu_ms() - before);
    let before = cpu_ms();
    write("watched");
    let delivered = collect(&events).len();
    println!(
        "burst: {} ms CPU watched vs {writing} ms unwatched, delivered {delivered}, lost {}",
        cpu_ms() - before,
        w.status().lost
    );
    w.stop();
}
