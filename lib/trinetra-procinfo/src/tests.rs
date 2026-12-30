use super::*;
use std::net::SocketAddr;
use std::time::Instant;

fn row(local: &str, remote: &str, state: TcpState, pid: u32) -> TcpRow {
    TcpRow { local: local.parse().unwrap(), remote: remote.parse().unwrap(), state, pid }
}

fn listen(local: &str, pid: u32) -> TcpRow {
    let remote = if local.starts_with('[') { "[::]:0" } else { "0.0.0.0:0" };
    row(local, remote, TcpState::Listen, pid)
}

fn pair(client: &str, c: u32, server: &str, s: u32) -> [TcpRow; 2] {
    [row(client, server, TcpState::Established, c), row(server, client, TcpState::Established, s)]
}

fn ends(rows: &[TcpRow]) -> Vec<(u32, u32, u16)> {
    match_links(rows).iter().map(|l| (l.client_pid, l.server_pid, l.server_port)).collect()
}

#[test]
fn links_ipv4_ipv6_mapped_and_dual_stack() {
    let mut r = vec![listen("127.0.0.1:80", 2)];
    r.extend(pair("127.0.0.1:5000", 1, "127.0.0.1:80", 2));
    assert_eq!(ends(&r), [(1, 2, 80)]);

    let mut r = vec![listen("[::1]:80", 2)];
    r.extend(pair("[::1]:5000", 1, "[::1]:80", 2));
    assert_eq!(ends(&r), [(1, 2, 80)]);

    // IPv4 client, server end reported as v4-mapped by a dual-stack listener
    let mut r = vec![listen("[::]:80", 2), row("127.0.0.1:5000", "127.0.0.1:80", TcpState::Established, 1)];
    r.push(row("[::ffff:127.0.0.1]:80", "[::ffff:127.0.0.1]:5000", TcpState::Established, 2));
    assert_eq!(ends(&r), [(1, 2, 80)]);
    assert_eq!(match_links(&r)[0].server_addr.to_string(), "127.0.0.1");

    // the computer's own LAN address
    let mut r = vec![listen("0.0.0.0:80", 2)];
    r.extend(pair("192.0.2.7:5000", 1, "192.0.2.7:80", 2));
    assert_eq!(ends(&r), [(1, 2, 80)]);
}

#[test]
fn links_many_clients_self_handoff_and_ambiguity() {
    let mut r = vec![listen("127.0.0.1:80", 9)];
    r.extend(pair("127.0.0.1:5001", 1, "127.0.0.1:80", 9));
    r.extend(pair("127.0.0.1:5002", 2, "127.0.0.1:80", 9));
    assert_eq!(ends(&r), [(1, 9, 80), (2, 9, 80)]);

    let mut r = vec![listen("127.0.0.1:80", 3)];
    r.extend(pair("127.0.0.1:5000", 3, "127.0.0.1:80", 3));
    assert_eq!(ends(&r), [(3, 3, 80)]);

    // the listener handed the socket to a worker
    let mut r = vec![listen("127.0.0.1:80", 4)];
    r.extend(pair("127.0.0.1:5000", 1, "127.0.0.1:80", 5));
    assert_eq!(ends(&r), [(1, 5, 80)]);

    // neither end listens, or both do, or the other end is elsewhere
    assert!(ends(&pair("127.0.0.1:5000", 1, "127.0.0.1:80", 2)).is_empty());
    let mut r = vec![listen("127.0.0.1:80", 2), listen("127.0.0.1:5000", 1)];
    r.extend(pair("127.0.0.1:5000", 1, "127.0.0.1:80", 2));
    assert!(ends(&r).is_empty());
    let r = [listen("0.0.0.0:80", 2), row("192.0.2.7:80", "198.51.100.1:5000", TcpState::Established, 2)];
    assert!(ends(&r).is_empty());
}

#[test]
fn proc_net_is_parsed() {
    let text = "  sl  local_address rem_address   st\n   0: 0100007F:1F90 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 4242 1\n bad\n";
    let rows = links::parse_proc_net(text);
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0].0.local, rows[0].0.state, rows[0].1), ("127.0.0.1:8080".parse::<SocketAddr>().unwrap(), TcpState::Listen, 4242));
}

/// (pid, start, parent (pid, start), name, path)
type Node<'a> = (u32, i64, Option<(u32, i64)>, &'a str, &'a str);

fn tree(list: &[Node<'_>]) -> HashMap<String, String> {
    let id = |pid: u32, t: i64| format!("{pid}-{t}");
    let procs: Vec<Proc> = list
        .iter()
        .map(|&(pid, t, parent, name, _)| Proc { id: id(pid, t), pid, parent_id: parent.map(|(p, t)| id(p, t)), name: name.into(), started_ms: Some(t), ..Proc::default() })
        .collect();
    let exes = list.iter().zip(&procs).filter(|(l, _)| !l.4.is_empty()).map(|(l, p)| (p.id.clone(), l.4.to_owned())).collect();
    Grouper.assign(&procs, &exes)
}

#[test]
fn grouping() {
    let app = r"C:\Users\u\AppData\Local\Programs\Ollama\ollama app.exe";
    let g = tree(&[
        (1, 1, None, "explorer.exe", r"C:\Windows\explorer.exe"),
        (2, 2, Some((1, 1)), "ollama app.exe", app),
        (3, 3, Some((2, 2)), "ollama.exe", r"C:\Users\u\AppData\Local\Programs\Ollama\ollama.exe"),
        (4, 4, Some((3, 3)), "llama-server.exe", r"C:\Users\u\AppData\Local\Programs\Ollama\lib\ollama\llama-server.exe"),
        (5, 5, Some((2, 2)), "msedgewebview2.exe", r"C:\Program Files (x86)\Microsoft\EdgeWebView\Application\149.0.1.2\msedgewebview2.exe"),
        (6, 6, Some((5, 5)), "msedgewebview2.exe", r"C:\Program Files (x86)\Microsoft\EdgeWebView\Application\149.0.1.2\msedgewebview2.exe"),
        (7, 7, Some((1, 1)), "notepad.exe", r"C:\Windows\System32\notepad.exe"),
        (8, 8, Some((2, 2)), "git.exe", r"C:\Program Files\Git\git.exe"),
        (9, 9, Some((1, 1)), "Update.exe", r"C:\Users\u\AppData\Local\Chat\Update.exe"),
        (10, 10, Some((9, 9)), "Chat.exe", r"C:\Users\u\AppData\Local\Chat\app-1.2.3\Chat.exe"),
        (11, 11, None, "Chat.exe", r"C:\Users\u\AppData\Local\Chat\app-1.3.0\Chat.exe"),
        (12, 12, Some((2, 2)), "hidden.exe", ""),
    ]);
    let ollama = g["2-2"].clone();
    assert!(ollama.ends_with("/ollama/ollama app.exe"));
    for id in ["3-3", "4-4", "5-5", "6-6"] {
        assert_eq!(g[id], ollama, "{id}");
    }
    assert!(g["7-7"].ends_with("notepad.exe"));
    assert!(g["8-8"].ends_with("git.exe"));
    assert_eq!(g["10-10"], g["9-9"]);
    assert_eq!(g["11-11"], "c:/users/u/appdata/local/chat/chat.exe");
    assert_eq!(g["12-12"], "hidden.exe");
}

#[test]
fn grouping_ignores_a_reused_parent_pid_and_shared_folders() {
    let g = tree(&[
        // the "parent" started after the child: its pid was reused
        (1, 50, None, "app.exe", r"C:\Apps\Tool\app.exe"),
        (2, 10, Some((1, 50)), "helper.exe", r"C:\Apps\Tool\bin\helper.exe"),
        (3, 60, None, "setup.exe", r"C:\Users\u\Downloads\setup.exe"),
        (4, 61, Some((3, 60)), "other.exe", r"C:\Users\u\Downloads\x\other.exe"),
    ]);
    assert!(g["2-10"].ends_with("helper.exe"));
    assert!(g["4-61"].ends_with("other.exe"));
}

#[test]
fn describes_common_processes() {
    assert!(describe("DWM.exe").unwrap().starts_with("Desktop Window Manager"));
    assert!(describe("Memory Compression").is_some());
    assert!(describe("something-else.exe").is_none());
}

#[cfg(windows)]
#[test]
fn live_own_process_and_identity() {
    let mut s = Sampler::new();
    let first = s.sample();
    assert!(first.errors.is_empty(), "{:?}", first.errors);
    assert!(first.system.cpu_pct.is_none() && first.system.mem.total_mb > 0.0);
    std::thread::sleep(std::time::Duration::from_millis(200));
    let second = s.sample();
    let me = second.procs.iter().find(|p| p.pid == std::process::id()).unwrap();
    let started = me.started_ms.unwrap();
    assert!(started <= second.ts_ms && second.ts_ms - started < 600_000, "{started}");
    assert!(me.cpu_pct.is_some() && me.private_ws_mb.unwrap() > 0.0 && me.ws_mb.unwrap() >= me.private_ws_mb.unwrap());
    assert!(me.threads.unwrap() > 0 && me.parent_id.is_some());
    assert_eq!(second.unreadable, 0);

    let id = identity(me.pid, me.started_ms).unwrap();
    let exe = std::env::current_exe().unwrap();
    assert_eq!(id.exe.unwrap().to_lowercase(), exe.to_string_lossy().to_lowercase());
    assert!(id.user.is_some());
    assert!(identity(me.pid, Some(started - 5000)).is_none());

    let explorer = second.procs.iter().find(|p| p.name.eq_ignore_ascii_case("explorer.exe"));
    if let Some(e) = explorer {
        assert_eq!(identity(e.pid, e.started_ms).unwrap().publisher.as_deref(), Some("Microsoft Corporation"));
    }
    let services = services();
    assert!(services.values().flatten().any(|s| s.name.eq_ignore_ascii_case("RpcSs")));
}

#[cfg(windows)]
#[test]
fn live_loopback_link_to_self() {
    for bind in ["127.0.0.1:0", "[::1]:0"] {
        let listener = std::net::TcpListener::bind(bind).unwrap();
        let client = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let _server = listener.accept().unwrap();
        let me = std::process::id();
        let port = client.local_addr().unwrap().port();
        let link = local_links().into_iter().find(|l| l.client_port == port).unwrap();
        assert_eq!((link.client_pid, link.server_pid, link.server_port), (me, me, listener.local_addr().unwrap().port()));
    }
}

#[cfg(windows)]
#[test]
fn live_sample_cost() {
    let mut s = Sampler::new();
    s.sample();
    let mut costs: Vec<f64> = (0..30)
        .map(|_| {
            std::thread::sleep(std::time::Duration::from_millis(100));
            let t = Instant::now();
            let n = s.sample().procs.len();
            assert!(n > 10);
            t.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    let mean = costs.iter().sum::<f64>() / 30.0;
    costs.sort_by(f64::total_cmp);
    println!("sample cost: median {:.1} ms, mean {mean:.1} ms, max {:.1} ms", costs[15], costs[29]);
    // generous: debug build on a loaded machine
    assert!(costs[15] < 100.0);
}

#[cfg(windows)]
#[test]
fn live_port_owner_and_protected_name() {
    let me = std::process::id();
    for bind in ["127.0.0.1:0", "[::1]:0"] {
        let tcp = std::net::TcpListener::bind(bind).unwrap();
        let udp = std::net::UdpSocket::bind(bind).unwrap();
        assert_eq!(port_owner(tcp.local_addr().unwrap().port(), false), Ok(Some(me)));
        assert_eq!(port_owner(udp.local_addr().unwrap().port(), true), Ok(Some(me)));
    }
    // this process may be opened, and a pid that can't exist has no name
    assert_eq!((protected_name(me), protected_name(u32::MAX - 1)), (None, None));
    // the RPC endpoint mapper: a protected service
    let rpc = port_owner(135, false).unwrap().unwrap();
    // an administrator may open it: then it isn't protected, and the caller's own lookup names it
    let expected = if crate::imp::can_open(rpc) { None } else { Some("svchost.exe") };
    assert_eq!(protected_name(rpc).as_deref(), expected);
    let t = Instant::now();
    (0..20).for_each(|_| drop(protected_name(rpc)));
    let start = t.elapsed().as_secs_f64() * 50.0;
    let t = Instant::now();
    (0..20).for_each(|_| _ = port_owner(135, false));
    println!("protected_name {start:.2} ms, port_owner {:.2} ms", t.elapsed().as_secs_f64() * 50.0);
}
