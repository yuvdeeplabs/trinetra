use super::*;

fn proc(pid: u32, name: &str, vram: Option<f64>) -> pi::Proc {
    pi::Proc { id: format!("{pid}-1"), pid, name: name.into(), vram_mb: vram, ..pi::Proc::default() }
}

#[test]
fn pressure_holds_until_another_is_clearly_higher() {
    let mut s = pi::Sample::default();
    s.ts_ms = 100_000;
    s.system.mem.total_mb = 1000.0;
    let ring = |cpu: f64, mem: f64| VecDeque::from([vec![Some(99_000.0), Some(cpu), Some(mem), None, None, None, None]]);
    let first = pressure(&ring(60.0, 500.0), &[], &s, None).expect("one");
    assert_eq!(first.resource, "cpu");
    let kept = pressure(&ring(60.0, 680.0), &[], &s, Some(&first)).expect("one");
    assert_eq!(kept.resource, "cpu", "8 points more isn't enough");
    assert_eq!(pressure(&ring(60.0, 800.0), &[], &s, Some(&first)).expect("one").resource, "memory");
    assert_eq!(pressure(&VecDeque::new(), &[], &s, None), None, "nothing measured");
}

#[test]
fn links_open_close_and_are_forgotten() {
    let procs = [proc(1, "client.exe", None), proc(2, "ollama.exe", None)];
    let app_of = HashMap::from([("1-1".to_owned(), "c".to_owned()), ("2-1".to_owned(), "o".to_owned())]);
    let l = pi::LocalLink { client_pid: 1, client_port: 50000, server_pid: 2, server_port: 11434, server_addr: std::net::IpAddr::from([127, 0, 0, 1]), state: "established".into() };
    let mut v = vec![];
    note_links(&mut v, &[l.clone(), l.clone()], &procs, &app_of, &[], 1000);
    assert_eq!((v.len(), v[0].connections, v[0].open), (1, 2, true));
    note_links(&mut v, &[], &procs, &app_of, &[], 5000);
    assert_eq!((v[0].open, v[0].last_ms), (false, 1000));
    note_links(&mut v, &[], &procs, &app_of, &[], 1000 + LINK_KEEP_MS);
    assert!(v.is_empty());
}

#[test]
fn a_loaded_model_names_its_worker_only_when_unambiguous() {
    let mut s = Sys::default();
    let mut x = pi::Sample::default();
    x.procs = vec![proc(1, "ollama.exe", None), proc(2, "llama-server.exe", Some(5000.0)), proc(3, "llama-server.exe", Some(9000.0))];
    s.app_of = x.procs.iter().map(|p| (p.id.clone(), "c:/x/ollama/ollama.exe".to_owned())).collect();
    s.sample = Some(x);
    let mb = 1_048_576u64;
    let v = serde_json::json!({"models": [{"name": "a", "size_vram": 5100 * mb}, {"name": "b", "size_vram": 20 * mb}]});
    let m = parse_models(&v, 11434, &s);
    assert_eq!((m[0].worker_pid, m[0].worker_basis), (Some(2), "inferred"));
    assert_eq!((m[1].worker_pid, m[1].worker_basis), (None, "unavailable"));
}

#[test]
fn minutes_hours_and_a_clock_ahead() {
    let s = Store::open(std::path::Path::new(":memory:")).expect("db");
    let now = 1_800_000_000 / HOUR * HOUR + 120;
    let a = s.app("k", "App").expect("app");
    for i in 1..=60 {
        let t = now - 120 - i * 60;
        s.db.execute("insert into sys_use(span,t,n,cpu,cpu_max) values(60,?1,30,10,50)", [t]).expect("row");
        if i <= 30 {
            s.db.execute("insert into app_use(span,t,app,n,cpu,mem) values(60,?1,?2,30,20,100)", [t, a]).expect("row");
        }
    }
    s.roll(now).expect("roll");
    let hour: (f64, f64) = s.db.query_row("select cpu, mem from app_use where span = 3600", [], |r| Ok((r.get(0)?, r.get(1)?))).expect("hour");
    assert_eq!(hour, (10.0, 100.0), "half an hour of 20 % is 10 % of the hour; memory is averaged while it ran");
    let n = |q: &str| s.db.query_row(q, [], |r| r.get::<_, i64>(0)).expect("count");
    s.db.execute("insert into sys_use(span,t,n,cpu,cpu_max) values(60,?1,30,10,50)", [now + 300 * 86_400 - 60]).expect("row");
    s.roll(now + 300 * 86_400).expect("roll");
    assert_eq!(n("select count(*) from sys_use where span = 60"), 61, "a jump ahead deletes nothing");
}

#[test]
fn bins_follow_the_stored_resolution() {
    let now = 1_800_000_000;
    assert_eq!(bin_width(now - 3600, now, 60, now), (60, 60));
    assert_eq!(bin_width(now - 86_400, now, 300, now), (60, 300));
    assert_eq!(bin_width(now - 30 * 86_400, now, 300, now), (3600, 10_800));
}

#[test]
fn the_most_loaded_gpu_is_named() {
    let mut s = pi::Sample::default();
    s.ts_ms = 100_000;
    s.system.mem.total_mb = 1000.0;
    s.gpus = vec![pi::Gpu::default(), pi::Gpu { dedicated_total_mb: Some(12_000.0), ..pi::Gpu::default() }];
    let sys = VecDeque::from([vec![Some(99_000.0), Some(20.0), Some(690.0), None, None, None, None]]);
    // the first GPU is the busier one at this instant, the second over the half minute
    let gpus = [VecDeque::from([vec![Some(90_000.0), Some(1.0), None, None], vec![Some(99_000.0), Some(99.0), None, None]]), VecDeque::from([vec![Some(90_000.0), Some(97.0), Some(3000.0), None], vec![Some(99_000.0), Some(95.0), Some(3000.0), None]])];
    let p = pressure(&sys, &gpus, &s, None).expect("one");
    assert_eq!((p.resource, p.gpu, p.pct.round()), ("gpu", Some(1), 96.0));
}

#[test]
fn the_graph_goes_on_after_a_restart() {
    let store = Store::open(std::path::Path::new(":memory:")).expect("db");
    let now: i64 = 1_800_000_000;
    for m in [1200, 180, 120] {
        store.db.execute("insert into sys_use(span,t,n,cpu,mem) values(60,?1,30,?2,500)", [now - m, m]).expect("row");
        store.db.execute("insert into gpu_use values(?1,'RTX#1',50,1000,null)", [now - m]).expect("row");
    }
    let mut s = Sys::default();
    let mut x = pi::Sample::default();
    x.ts_ms = now * 1000;
    x.gpus = vec![pi::Gpu { name: Some("Other".into()), ..pi::Gpu::default() }, pi::Gpu { name: Some("RTX".into()), ..pi::Gpu::default() }];
    s.sample = Some(x);
    s.points.push_back(vec![Some((now * 1000) as f64), Some(1.0), None, None, None, None, None]);
    s.gpu_points = vec![VecDeque::new(), VecDeque::new()];
    resume(&store, &mut s).expect("resumed");
    let cpu: Vec<_> = s.points.iter().map(|p| p[1]).collect();
    assert_eq!(cpu, [Some(180.0), Some(120.0), Some(1.0)], "15 minutes, oldest first");
    assert_eq!(s.points[0][3], None, "the disk's busy time isn't stored: unknown");
    assert_eq!((s.gpu_points[0].len(), s.gpu_points[1].len()), (0, 2));
}

#[test]
fn programs_have_readable_names() {
    assert_eq!(readable("dwm.exe", None, None), "Desktop Window Manager");
    assert_eq!(readable("dwm.exe", Some("C:\\Users\\x\\dwm.exe"), None), "dwm", "not Windows' own");
    assert_eq!(readable("zzhelper.exe", None, Some("Example Helper")), "Example Helper");
    assert_eq!(readable("zzhelper.exe", None, Some("zzhelper.exe")), "zzhelper");
}

#[test]
fn a_protected_service_gets_its_listed_name() {
    let mut p = pi::Proc::default();
    (p.name, p.pid) = ("zzsvc.exe".into(), 7);
    let one = HashMap::from([(7, vec!["Example Device Service".to_owned()])]);
    let two = HashMap::from([(7, vec!["A service".to_owned(), "B service".to_owned()])]);
    let name = |s: &HashMap<u32, Vec<String>>| app_row("zzsvc", &[&p], &HashMap::new(), s).name;
    assert_eq!((name(&one).as_str(), name(&two).as_str()), ("Example Device Service", "zzsvc"));
}

#[test]
fn a_minute_is_handed_over_and_stored() {
    let mut store = Store::open(std::path::Path::new(":memory:")).expect("db");
    let mut s = Sys { apps: vec![AppRow { id: "a".into(), name: "A".into(), cpu_pct: Some(50.0), ..AppRow::default() }], ..Sys::default() };
    s.points.push_back(vec![Some(0.0), Some(20.0), None, None, None, None, None]);
    let (mut m, mut rolled) = (Minute::default(), 0);
    let at = |s: &mut Sys, ts_ms: i64| {
        let mut x = pi::Sample::default();
        x.ts_ms = ts_ms;
        s.sample = Some(x);
    };
    at(&mut s, 600_000);
    assert!(m.add(&s).is_none());
    at(&mut s, 602_000);
    assert!(m.add(&s).is_none());
    at(&mut s, 660_000);
    m.add(&s).expect("the first minute").write(Some(&mut store), &mut rolled);
    let row: (i64, i64, f64, Option<f64>) = store.db.query_row("select t, n, cpu, mem from sys_use", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).expect("row");
    assert_eq!(row, (600, 2, 20.0, None), "memory wasn't measured: null, not zero");
    assert_eq!(store.db.query_row("select cpu from app_use", [], |r| r.get::<_, f64>(0)).expect("app"), 50.0);
}

/// This computer, read only: `cargo test … system_live -- --ignored --nocapture`
#[test]
#[ignore = "reads this computer's processes"]
fn system_live() {
    let mut sampler = pi::Sampler::new();
    take(sampler.sample(), &pi::local_links());
    std::thread::sleep(Duration::from_secs(2));
    let t = Instant::now();
    take(sampler.sample(), &pi::local_links());
    println!("sample and join {:?}", t.elapsed());
    println!("{:#?}", models());
    let s = sys();
    println!("{:#?}\n{:?}", Memory::of(s.sample.as_ref().expect("sample")), s.pressure);
    let mut apps = s.apps.clone();
    apps.sort_by(|a, b| b.private_mb.unwrap_or(0.0).total_cmp(&a.private_mb.unwrap_or(0.0)));
    for a in apps.iter().take(12) {
        println!("{} | {} | {:?} | {} procs | cpu {:?} | {:?} MB | gpu {:?} | vram {:?}", a.name, a.id.rsplit('/').next().unwrap_or(""), a.publisher, a.processes, a.cpu_pct, a.private_mb, a.gpu_pct, a.vram_mb);
    }
    for l in s.links.iter().take(20) {
        println!("{} -> {}:{} x{}", l.client_name, l.server_name, l.port, l.connections);
    }
}
