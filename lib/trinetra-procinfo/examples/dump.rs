//! Prints readings for comparison with Task Manager: `cargo run -p trinetra-procinfo --example dump`.
#![allow(clippy::print_stdout)]
use std::time::{Duration, Instant};
use trinetra_procinfo::{Grouper, Sampler, identity, local_links, services};

fn main() {
    let mut s = Sampler::new();
    let t = Instant::now();
    s.sample();
    println!("first sample {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
    let mut costs = Vec::new();
    let mut last = None;
    let mut gpu_reads = String::new();
    for _ in 0..15 {
        std::thread::sleep(Duration::from_millis(400));
        let t = Instant::now();
        last = Some(s.sample());
        costs.push(t.elapsed().as_secs_f64() * 1e3);
        gpu_reads.push(if last.as_ref().is_some_and(|x| x.gpu_ts_ms == Some(x.ts_ms)) { 'G' } else { '-' });
    }
    println!("sample costs ms: {}", costs.iter().map(|c| format!("{c:.1}")).collect::<Vec<_>>().join(" "));
    println!("calls that read the GPU counters: {gpu_reads}");
    let Some(x) = last else { return };
    println!("{} processes, unreadable {}, errors {:?}, unavailable {:?}", x.procs.len(), x.unreadable, x.errors, x.unavailable);
    println!("cpu {:?} disk r {:?} w {:?} busy {:?} uptime {:?}", x.system.cpu_pct, x.system.disk_read_bps, x.system.disk_write_bps, x.system.disk_busy_pct, x.system.uptime_s);
    println!("{:#?}", x.system.mem);
    for g in &x.gpus {
        println!("GPU {:?} util {:?} dedicated {:?}/{:?} shared {:?} {:?}", g.name, g.util_pct, g.dedicated_used_mb, g.dedicated_total_mb, g.shared_used_mb, g.engines);
    }
    let mut procs = x.procs.clone();
    procs.sort_by(|a, b| b.private_mb.unwrap_or(0.0).total_cmp(&a.private_mb.unwrap_or(0.0)));
    println!("top by private: name pid private ws private_ws vram cpu");
    for p in procs.iter().take(10) {
        println!("  {} {} {:.0?} {:.0?} {:.0?} {:.0?} {:.1?}", p.name, p.pid, p.private_mb, p.ws_mb, p.private_ws_mb, p.vram_mb, p.cpu_pct);
    }
    procs.sort_by(|a, b| b.private_ws_mb.unwrap_or(0.0).total_cmp(&a.private_ws_mb.unwrap_or(0.0)));
    println!("top by private working set");
    for p in procs.iter().take(10) {
        println!("  {} {} {:.0?}", p.name, p.pid, p.private_ws_mb);
    }
    let t = Instant::now();
    let exes: std::collections::HashMap<_, _> = x.procs.iter().filter_map(|p| Some((p.id.clone(), identity(p.pid, p.started_ms)?.exe?))).collect();
    println!("identity: {} of {} paths in {:.0} ms", exes.len(), x.procs.len(), t.elapsed().as_secs_f64() * 1e3);
    let apps = Grouper.assign(&x.procs, &exes);
    let distinct: std::collections::HashSet<_> = apps.values().collect();
    println!("{} apps", distinct.len());
    let t = Instant::now();
    let svc = services();
    println!("{} service hosts in {:.1} ms", svc.len(), t.elapsed().as_secs_f64() * 1e3);
    let t = Instant::now();
    let links = local_links();
    println!("{} local links in {:.1} ms", links.len(), t.elapsed().as_secs_f64() * 1e3);
}
