#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::similar_names,
    clippy::doc_markdown
)]

#[path = "testdata/frames.rs"]
mod frames;

use super::analysis::{self, Note};
use super::capture::{self, Limits, Recorder};
use super::decode::{self, AppProto, DLT_EN10MB, DLT_RAW, Net, TcpOpt, Transport};
use super::filter;
use super::ring::{Record, Ring};
use super::tools;
use sniffnet_packet_parser::LinkType;
use frames::*;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const MIB: u64 = 1024 * 1024;

fn dec(f: &[u8]) -> decode::Decoded {
    decode::decode(f, u32::try_from(f.len()).unwrap(), DLT_EN10MB)
}

fn rec(f: &[u8], ts_us: i64) -> Record {
    Record::new(ts_us, u32::try_from(f.len()).unwrap(), f, DLT_EN10MB, dec(f))
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

// ---------------------------------------------------------------------------------------------
// Decoding

#[test]
fn ethernet_vlan_ipv4_udp() {
    let f = vlan_udp4(&dns_query());
    let d = dec(&f);
    assert_eq!(d.vlans.len(), 1);
    assert_eq!(d.vlans[0].id, 42);
    assert_eq!(d.vlans[0].pcp, 3);
    assert!(matches!(d.net, Some(Net::V4 { ttl: 64, dont_fragment: true, .. })));
    assert_eq!(d.ports(), Some((50_000, 53)));
    assert_eq!(d.headers_end, 14 + 4 + 20 + 8);
    assert_eq!(d.protocol(), "DNS");
}

#[test]
fn tcp_options_are_decoded() {
    let d = dec(&tcp4_syn_with_options());
    let t = d.tcp().unwrap();
    assert!(t.has(decode::TCP_SYN));
    assert_eq!(t.mss(), Some(1460));
    assert_eq!(t.window_scale(), Some(7));
    assert!(t.options.contains(&TcpOpt::SackPermitted));
    assert!(t.options.contains(&TcpOpt::Timestamp(11, 0)));
    assert_eq!(t.segment_len, 0);
    assert!(decode::info(&d).contains("[SYN]"));
    let tree = decode::tree(&d);
    assert!(tree.iter().any(|n| n.name == "Transmission Control Protocol"));
}

#[test]
fn ipv6_udp_and_icmp() {
    let d = dec(&udp6(40_000, 9999, b"hello"));
    assert!(matches!(&d.net, Some(Net::V6 { protocol: 17, .. })));
    assert_eq!(d.udp_payload_len(), Some(5));
    assert_eq!(d.protocol(), "UDP");

    let d = dec(&icmp4_echo());
    assert!(matches!(d.transport, Some(Transport::Icmp { v6: false, kind: 8, code: 0, .. })));
    assert!(decode::info(&d).starts_with("Echo request"));
    let d = dec(&icmp6_echo());
    assert!(matches!(d.transport, Some(Transport::Icmp { v6: true, kind: 128, .. })));
}

#[test]
fn dns_query_and_response() {
    let d = dec(&udp4(50_000, 53, &dns_query()));
    let Some(AppProto::Dns(q)) = &d.app else { panic!("no dns") };
    assert!(!q.response);
    assert_eq!(q.id, 0x1234);
    assert_eq!(q.questions[0].0, "example.com");
    let d = dec(&udp4(53, 50_000, &dns_response()));
    let Some(AppProto::Dns(r)) = &d.app else { panic!("no dns") };
    assert!(r.response);
    assert_eq!(r.answers[0].data, "192.0.2.1");
    assert!(decode::info(&d).contains("192.0.2.1"));
}

#[test]
fn tls_client_hello_metadata() {
    let d = dec(&tcp4(true, 1, Some(1), "P", 500, &client_hello_record()));
    let Some(AppProto::Tls(t)) = &d.app else { panic!("no tls") };
    let h = t.hello.as_ref().unwrap();
    assert_eq!(h.handshake_type, 1);
    assert_eq!(h.sni.as_deref(), Some("example.com"));
    assert_eq!(h.alpn, vec!["h2", "http/1.1"]);
    assert_eq!(h.supported_versions, vec![0x0304, 0x0303]);
    assert!(!h.partial);
    // a hello cut by the segment boundary is flagged, not guessed
    let rec = client_hello_record();
    let d = dec(&tcp4(true, 1, Some(1), "P", 500, &rec[..40]));
    let Some(AppProto::Tls(t)) = &d.app else { panic!("no tls") };
    assert!(t.hello.as_ref().unwrap().partial);
    assert!(!t.hello.as_ref().unwrap().cut);
    // the same bytes cut by the capture's snapshot length are labelled as such
    let f = tcp4(true, 1, Some(1), "P", 500, &rec);
    let d = decode::decode(&f[..f.len() - 20], u32::try_from(f.len()).unwrap(), DLT_EN10MB);
    let Some(AppProto::Tls(t)) = &d.app else { panic!("no tls") };
    assert!(t.hello.as_ref().unwrap().cut);
    assert!(decode::info(&d).contains("cut by capture length"));
}

#[test]
fn quic_initial_sni() {
    let dcid = [8, 7, 6, 5, 4, 3, 2, 1];
    let packet = crate::backend::quic::tests::protect(&dcid, 0, &crypto_frame());
    let d = dec(&udp4(50_001, 443, &packet));
    let Some(AppProto::Quic(q)) = &d.app else { panic!("no quic") };
    assert_eq!(q.version, Some(1));
    assert_eq!(q.packet_type, "Initial");
    assert_eq!(q.dcid, dcid);
    assert_eq!(q.hello.as_ref().and_then(|h| h.sni.as_deref()), Some("example.com"));
}

#[test]
fn truncated_malformed_fragmented_never_panic() {
    let full = tcp4(true, 1, Some(1), "P", 500, SECRET);
    // every prefix, and every single-byte corruption of the IP/TCP headers, decodes safely
    for n in 0..full.len() {
        let d = decode::decode(&full[..n], u32::try_from(full.len()).unwrap(), DLT_EN10MB);
        assert_ne!(d.issues & decode::ISSUE_TRUNCATED, 0);
    }
    for i in 14..54 {
        for v in [0u8, 0xff, 0x0f, 0x50] {
            let mut f = full.clone();
            f[i] = v;
            let _ = dec(&f);
            let _ = decode::decode(&f[14..], 100, DLT_RAW);
        }
    }
    for lt in [0, 12, 108, 113, 228, 229, 276, 9999] {
        let _ = decode::decode(&[1, 2, 3], 3, lt);
        let _ = decode::decode(&full, 3, lt);
    }
    // bad IHL is malformed
    let mut bad = full.clone();
    bad[14] = 0x41;
    assert_ne!(dec(&bad).issues & decode::ISSUE_MALFORMED, 0);
    // a cut TCP header is malformed, not decoded as TCP
    let d = dec(&full[..14 + 20 + 10]);
    assert!(d.tcp().is_none());
    // an IPv4 first fragment (MF set) is flagged and not decoded beyond IP
    let mut frag = udp4(1000, 2000, SECRET);
    frag[14 + 6] |= 0x20;
    let d = dec(&frag);
    assert_ne!(d.issues & decode::ISSUE_FRAGMENT, 0);
    assert!(matches!(d.transport, Some(Transport::Other { protocol: 17 })));
    assert!(decode::info(&d).contains("fragment"));
}

#[test]
fn header_mode_keeps_no_payload() {
    let frames = [
        tcp4(true, 1, Some(1), "P", 500, SECRET),
        tcp4(true, 1, Some(1), "P", 500, &client_hello_record()),
        udp4(50_000, 9999, SECRET),
        udp6(50_000, 9999, SECRET),
        icmp4_echo(),
        icmp6_echo(),
        vlan_udp4(SECRET),
    ];
    for f in &frames {
        assert!(contains(f, SECRET));
        let r = rec(f, 0);
        assert!(!contains(&r.header_bytes, SECRET), "header bytes kept payload");
        assert!(r.header_bytes.len() <= decode::MAX_HEADER_BYTES);
        let dump = format!("{r:?}{}", decode::info(&r.decoded));
        assert!(!dump.contains("SECRET-PAYLOAD"), "decoded record kept payload: {dump}");
        assert!(r.decoded.payload_captured >= SECRET.len());
    }
}

// ---------------------------------------------------------------------------------------------
// Ring

#[test]
fn ring_caps_packets_and_bytes() {
    let f = tcp4(true, 1, Some(1), "P", 500, SECRET);
    let mut r = Ring::with_caps(100, usize::MAX);
    for i in 0..250 {
        r.push(rec(&f, i));
    }
    assert_eq!(r.len(), 100);
    assert_eq!(r.evicted, 150);
    assert_eq!(r.iter().next().unwrap().id, 151);
    assert!(r.get(151).is_some() && r.get(150).is_none() && r.get(250).is_some());

    let one = {
        let mut probe = Ring::with_caps(10, usize::MAX);
        probe.push(rec(&f, 0));
        probe.bytes()
    };
    let mut r = Ring::with_caps(1_000_000, one * 10);
    for i in 0..100 {
        r.push(rec(&f, i));
    }
    assert!(r.bytes() <= one * 10);
    assert_eq!(r.len(), 10);
}

// ---------------------------------------------------------------------------------------------
// Analysis

fn analyze(frames: &[(Vec<u8>, i64)]) -> (analysis::Analysis, Vec<u64>) {
    let mut ring = Ring::default();
    for (f, ts) in frames {
        ring.push(rec(f, *ts));
    }
    let ids = ring.iter().map(|r| r.id).collect();
    (analysis::analyze(ring.iter()), ids)
}

#[test]
fn tcp_handshake_rtt_and_lifecycle() {
    let (a, ids) = analyze(&[
        (tcp4(true, 1000, None, "S", 64240, &[]), 1_000_000),
        (tcp4(false, 5000, Some(1001), "S", 65535, &[]), 1_020_000),
        (tcp4(true, 1001, Some(5001), "", 1000, &[]), 1_020_500),
        (tcp4(true, 1001, Some(5001), "P", 1000, &[1; 100]), 1_021_000),
        (tcp4(false, 5001, Some(1101), "F", 1000, &[]), 1_030_000),
        (tcp4(true, 1101, Some(5002), "F", 1000, &[]), 1_031_000),
    ]);
    let f = a.flows.values().next().unwrap();
    let t = f.tcp.as_ref().unwrap();
    assert_eq!(t.handshake_rtt_us, Some(20_000));
    assert_eq!(t.ack_delay_us, Some(500));
    assert_eq!(t.state, "closed (FIN both ways)");
    assert_eq!(t.retransmissions, 0);
    assert_eq!(a.notes[&ids[1]], vec![Note::HandshakeSynAck { rtt_us: 20_000 }]);
    assert_eq!(a.relative[&ids[3]], (Some(1), Some(1)));
}

#[test]
fn tcp_retransmission_dup_ack_ooo_gap() {
    let p = |seq: u32, ts: i64| (tcp4(true, seq, Some(1), "P", 1000, &[0; 100]), ts);
    let ack = |n: u32, ts: i64| (tcp4(false, 1, Some(n), "", 1000, &[]), ts);
    let (a, ids) = analyze(&[
        p(1, 0),
        p(101, 1_000),
        p(301, 2_000),         // 201..301 missing: gap
        p(201, 3_000),         // fills the gap within 3 ms: out of order
        ack(201, 10_000),
        ack(201, 11_000),      // dup ack 1
        ack(201, 12_000),      // dup ack 2
        p(101, 500_000),       // already acked: retransmission
        p(401, 501_000),
        p(301, 900_000),       // old, not acked, long after: retransmission
        (tcp4(false, 1, Some(501), "", 0, &[]), 901_000), // zero window
    ]);
    assert_eq!(a.notes[&ids[2]], vec![Note::PreviousSegmentNotCaptured]);
    assert_eq!(a.notes[&ids[3]], vec![Note::OutOfOrder]);
    assert_eq!(a.notes[&ids[5]], vec![Note::DuplicateAck { count: 1 }]);
    assert_eq!(a.notes[&ids[6]], vec![Note::DuplicateAck { count: 2 }]);
    assert_eq!(a.notes[&ids[7]], vec![Note::Retransmission]);
    assert_eq!(a.notes[&ids[9]], vec![Note::Retransmission]);
    assert!(a.notes[&ids[10]].contains(&Note::ZeroWindow));
    let t = a.flows.values().next().unwrap().tcp.clone().unwrap();
    assert_eq!((t.retransmissions, t.out_of_order, t.not_captured, t.duplicate_acks), (2, 1, 1, 2));
    assert_eq!(t.state, "active (handshake not retained)");
}

#[test]
fn udp_flow_counts_without_loss() {
    let (a, _) = analyze(&[
        (udp4(5000, 6000, &[0; 10]), 1_000_000),
        (udp4(5000, 6000, &[0; 30]), 1_200_000),
        (udp4(5000, 6000, &[0; 20]), 2_100_000),
    ]);
    let f = a.flows.values().next().unwrap();
    let u = f.udp.as_ref().unwrap();
    assert_eq!(f.packets_lo_to_hi + f.packets_hi_to_lo, 3);
    assert_eq!((u.min_len, u.max_len, u.total_payload), (Some(10), Some(30), 60));
    assert_eq!(u.activity, vec![[1, 2], [2, 1]]);
    assert!(a.notes.is_empty(), "no loss or other inference for UDP");
}

#[test]
fn flow_key_round_trips() {
    let r = rec(&tcp4(false, 1, Some(1), "", 10, &[]), 0);
    let (k, lo_to_hi) = analysis::FlowKey::of(&r).unwrap();
    assert!(!lo_to_hi);
    assert_eq!(analysis::FlowKey::parse(&k.id()), Some(k));
    assert_eq!(analysis::FlowKey::parse("tcp 1.2.3.4 1 x 2"), None);
}

// ---------------------------------------------------------------------------------------------
// Filters

fn matches(expr: &str, f: &[u8], app: Option<(&str, &str)>, notes: &[Note]) -> bool {
    let e = filter::parse(expr).unwrap().unwrap();
    filter::eval(&e, &rec(f, 0), &filter::Ctx { app, notes })
}

#[test]
fn display_filters() {
    let syn = tcp4(true, 1, None, "S", 10, &[]);
    let dns = udp4(50_000, 53, &dns_query());
    let hello = tcp4(true, 1, Some(1), "P", 500, &client_hello_record());
    assert!(matches("tcp and tcp.syn", &syn, None, &[]));
    assert!(matches("port 443 && ip.dst == 198.51.100.0/24", &syn, None, &[]));
    assert!(matches("ip 192.0.2.10", &syn, None, &[]));
    assert!(!matches("ip != 192.0.2.10", &syn, None, &[]));
    assert!(matches("not udp", &syn, None, &[]));
    assert!(matches("dns and dns.name ~ example", &dns, None, &[]));
    assert!(matches("udp || (tcp && tcp.rst)", &dns, None, &[]));
    assert!(matches("sni == \"example.com\"", &hello, None, &[]));
    assert!(matches("len > 60", &hello, None, &[]));
    assert!(matches("app == firefox", &syn, Some(("firefox", "Firefox")), &[]));
    assert!(!matches("app == firefox", &syn, None, &[]));
    assert!(matches("note == retransmission", &syn, None, &[Note::Retransmission]));
    assert!(filter::parse("").unwrap().is_none());
    for bad in ["ip 999.1.1.1", "port abc", "(tcp", "bogus", "port ~ 4", "tcp and", "\"open"] {
        assert!(filter::parse(bad).is_err(), "{bad} should be rejected");
    }
    assert!(filter::parse(&"(".repeat(100)).is_err());
    assert!(filter::parse(&"tcp or ".repeat(200)).is_err());
}

#[test]
fn bpf_capture_filter_in_user_space() {
    let Ok(bpf) = filter::Bpf::compile("tcp port 443", DLT_EN10MB) else {
        println!("libpcap unavailable: BPF test skipped");
        return;
    };
    assert!(bpf.matches(&tcp4(true, 1, None, "S", 10, &[])));
    assert!(!bpf.matches(&udp4(50_000, 53, &dns_query())));
    assert!(filter::Bpf::compile("tcp port", DLT_EN10MB).is_err());
    assert!(filter::Bpf::compile("tcp\nport 1", DLT_EN10MB).is_err());
}

// ---------------------------------------------------------------------------------------------
// Rolling capture

struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> Self {
        let p = std::env::temp_dir().join(format!("trinetra-lab-{tag}-{}-{:?}", std::process::id(), Instant::now()).replace([':', ' ', '.'], "_"));
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn limits() -> Limits {
    Limits {
        segment_bytes: MIB,
        segment_seconds: 60,
        ring_bytes: 3 * MIB,
        protected_bytes: 2 * MIB,
        duration_seconds: 3600,
        min_free_bytes: 256 * MIB,
    }
}

type Free = std::sync::Arc<std::sync::atomic::AtomicU64>;

/// Recorder with an injected free-space function.
fn recorder(dir: &Path, free: &Free) -> Recorder {
    let free = std::sync::Arc::clone(free);
    Recorder::start(
        dir.join("captures"),
        limits(),
        Box::new(move |_| Some(free.load(std::sync::atomic::Ordering::Relaxed))),
    )
    .unwrap()
}

fn plenty() -> Free {
    std::sync::Arc::new(std::sync::atomic::AtomicU64::new(100 * 1024 * MIB))
}

/// Writes about `kib` KiB of 1.4 kB frames.
fn write_kib(r: &mut Recorder, kib: u64, now: Instant) {
    let frame = tcp4(true, 1, Some(1), "P", 500, &[0x55; 1400]);
    let per = 16 + frame.len() as u64;
    for i in 0..(kib * 1024 / per) {
        r.write(1_700_000_000_000_000 + i as i64, &frame, frame.len() as u32, DLT_EN10MB, now);
    }
}

fn ring_total(dir: &Path) -> u64 {
    capture::segments(dir).iter().filter(|s| !s.protected).map(|s| s.bytes).sum()
}

#[test]
fn rotation_and_ring_cap() {
    let t = TempDir::new("ring");
    let mut r = recorder(&t.0, &plenty());
    let caps = t.0.join("captures");
    let now = Instant::now();
    write_kib(&mut r, 2600, now);
    // size rotation: segments of at most 1 MiB
    let segs = capture::segments(&caps);
    assert!(segs.len() >= 3, "{segs:?}");
    write_kib(&mut r, 4000, now);
    r.stop("test").unwrap();
    let segs = capture::segments(&caps);
    assert!(segs.iter().all(|s| s.bytes <= MIB), "{segs:?}");
    assert!(ring_total(&caps) <= 3 * MIB, "ring exceeded its cap: {}", ring_total(&caps));
    assert_eq!(r.status().packets_written, 6600 * 1024 / (16 + 1454));
    // files are readable pcap (via libpcap, where installed), with the original timestamps
    if let Ok(mut cap) = pcap::Capture::from_file(caps.join(&segs[0].name)) {
        let p = cap.next_packet().unwrap();
        assert_eq!(p.header.caplen, 1454);
        #[allow(clippy::useless_conversion)]
        let secs = i64::from(p.header.ts.tv_sec);
        assert_eq!(secs, 1_700_000_000);
    }
}

#[test]
fn time_rotation_duration_and_low_disk() {
    let t = TempDir::new("time");
    let free = plenty();
    let mut r = recorder(&t.0, &free);
    let caps = t.0.join("captures");
    let t0 = Instant::now();
    write_kib(&mut r, 10, t0);
    r.tick(t0 + Duration::from_secs(61)); // segment age limit
    write_kib(&mut r, 10, t0 + Duration::from_secs(62));
    assert_eq!(capture::segments(&caps).len(), 2);
    // free space falls below the minimum: recording stops, files are kept
    free.store(100 * MIB, std::sync::atomic::Ordering::Relaxed);
    r.tick(t0 + Duration::from_secs(70));
    assert!(!r.is_recording());
    assert!(r.status().stop_reason.unwrap().contains("free disk space"));
    write_kib(&mut r, 10, t0 + Duration::from_secs(71));
    assert_eq!(capture::segments(&caps).len(), 2);

    let t2 = TempDir::new("dur");
    let mut r = recorder(&t2.0, &plenty());
    r.tick(Instant::now() + Duration::from_secs(3601));
    assert!(r.status().stop_reason.unwrap().contains("duration"));
    // starting with too little space is refused
    let low: Free = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(MIB));
    let l2 = std::sync::Arc::clone(&low);
    assert!(Recorder::start(t2.0.join("c2"), limits(), Box::new(move |_| Some(l2.load(std::sync::atomic::Ordering::Relaxed)))).is_err());
}

#[test]
fn protected_segments_have_their_own_cap() {
    let t = TempDir::new("protect");
    let mut r = recorder(&t.0, &plenty());
    let caps = t.0.join("captures");
    let now = Instant::now();
    write_kib(&mut r, 1500, now);
    r.rotate_now().unwrap();
    let saved = capture::protect(&caps, limits().protected_bytes, None).unwrap();
    assert_eq!(saved, 2);
    // protected segments survive ring rotation
    write_kib(&mut r, 4000, now);
    r.rotate_now().unwrap();
    let segs = capture::segments(&caps);
    assert_eq!(segs.iter().filter(|s| s.protected).count(), 2);
    // saving more than the protected cap allows is refused; nothing moves
    let err = capture::protect(&caps, limits().protected_bytes, None).unwrap_err();
    assert!(err.contains("limit"), "{err}");
    assert_eq!(capture::segments(&caps).iter().filter(|s| s.protected).count(), 2);
    r.stop("test").unwrap();
    // delete history removes only Trinetra's segments
    std::fs::write(caps.join("notes.txt"), b"keep").unwrap();
    std::fs::write(caps.join("saved").join("export.pcap"), b"keep").unwrap();
    assert!(capture::delete_all(&caps).unwrap() >= 3);
    assert!(capture::segments(&caps).is_empty());
    assert!(caps.join("notes.txt").is_file() && caps.join("saved").join("export.pcap").is_file());
}

#[test]
fn limits_and_names_are_validated() {
    assert!(Limits::default().validate().is_ok());
    assert!(Limits { ring_bytes: u64::MAX, ..Limits::default() }.validate().is_err());
    assert!(Limits { segment_bytes: 400 * MIB, ring_bytes: 512 * MIB, ..Limits::default() }.validate().is_err());
    assert!(capture::valid_name("ring-000001700000-000001.pcap"));
    assert!(capture::valid_name("saved-000001700000-000001.pcap"));
    for bad in ["../ring-1.pcap", "ring-1.pcap/..", "ring-1.txt", "other.pcap", "ring-1\\x.pcap", "ring-..pcap"] {
        assert!(!capture::valid_name(bad), "{bad}");
    }
    let base = Path::new("caps");
    assert_eq!(capture::segment_path(base, "saved-1-1.pcap"), Some(base.join("saved").join("saved-1-1.pcap")));
    assert_eq!(capture::segment_path(base, "x/../ring-1.pcap"), None);
}

// ---------------------------------------------------------------------------------------------
// Wireshark tools

#[test]
fn tshark_arguments_are_fixed_vectors() {
    let f = Path::new("c.pcap");
    let a = tools::dissect_args(f, Some("tcp.port == 443 && dns"), 10_000).unwrap();
    let a: Vec<String> = a.iter().map(|s| s.to_string_lossy().into_owned()).collect();
    assert_eq!(a, ["-n", "-r", "c.pcap", "-Y", "tcp.port == 443 && dns", "-c", "500", "-T", "json"]);
    let a = tools::dissect_args(f, Some("  "), 0).unwrap();
    assert_eq!(a.len(), 7);
    assert!(tools::dissect_args(f, Some("-X lua_script:x.lua"), 1).is_err());
    for bad in ["tcp\nudp", "tcp\u{0}", "a\u{7}"] {
        assert!(tools::dissect_args(f, Some(bad), 1).is_err(), "{bad:?}");
    }
    assert!(tools::validate_display_filter(&"x".repeat(600)).is_err());
    assert!(tools::validate_display_filter("ip.addr == 192.0.2.1 and tls.handshake").is_ok());
    let c = tools::conversation_args(f, "tcp").unwrap();
    assert_eq!(c.last().unwrap().to_string_lossy(), "conv,tcp");
    assert!(tools::conversation_args(f, "tcp;rm").is_err());
}

fn sleeper() -> (PathBuf, Vec<std::ffi::OsString>) {
    if cfg!(windows) {
        ("powershell".into(), ["-NoProfile", "-Command", "Start-Sleep -Seconds 20"].iter().map(Into::into).collect())
    } else {
        ("sleep".into(), vec!["20".into()])
    }
}

fn flood() -> (PathBuf, Vec<std::ffi::OsString>) {
    if cfg!(windows) {
        ("powershell".into(), ["-NoProfile", "-Command", "while ($true) { 'xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx' }"].iter().map(Into::into).collect())
    } else {
        ("yes".into(), Vec::new())
    }
}

#[test]
fn subprocess_timeout_and_output_cap() {
    let (p, a) = sleeper();
    let started = Instant::now();
    let out = tools::run_bounded(&p, &a, Duration::from_millis(1500), 1024).unwrap();
    assert!(out.timed_out);
    assert!(started.elapsed() < Duration::from_secs(10));
    let (p, a) = flood();
    let out = tools::run_bounded(&p, &a, Duration::from_secs(20), 64 * 1024).unwrap();
    assert!(out.truncated);
    assert!(out.stdout.len() <= 64 * 1024);
    assert!(tools::run_bounded(Path::new("definitely-not-a-program-xyz"), &[], Duration::from_secs(1), 10).is_err());
}

#[test]
fn tshark_on_synthetic_capture_if_installed() {
    let t = tools::detect();
    println!("tools: {t:?}");
    if t.tshark.is_none() {
        return;
    }
    let dir = TempDir::new("tshark");
    let file = dir.0.join("fixture.pcap");
    std::fs::write(&file, pcap_file(&[tcp4(true, 1, None, "S", 10, &[]), udp4(50_000, 53, &dns_query())])).unwrap();
    let v = tools::dissect(&file, Some("dns"), 10).unwrap();
    assert_eq!(v.as_array().map(Vec::len), Some(1));
    assert!(tools::dissect(&file, Some("this is not a filter"), 10).is_err());
    let conv = tools::conversations(&file, "tcp").unwrap();
    assert!(conv.contains("TCP Conversations"));
}

// ---------------------------------------------------------------------------------------------
// Live (run manually: cargo test -p sniffnet --lib packets::tests::live -- --ignored --nocapture)

#[test]
#[ignore = "captures live traffic on the default interface and starts curl"]
fn live_header_mode() {
    use crate::backend::Monitor;
    let monitor = Monitor::start(None);
    let started = Instant::now();
    while monitor.lab_status().interface.is_none() && started.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(250));
    }
    super::set_mode(super::Mode::Headers, false, None).unwrap();
    let until = Instant::now() + Duration::from_secs(10);
    for url in ["https://example.com", "https://www.wikipedia.org"] {
        let ok = std::process::Command::new("curl")
            .args(["-s", "-o", if cfg!(windows) { "NUL" } else { "/dev/null" }, "-m", "8", url])
            .status();
        println!("curl {url}: {ok:?}");
    }
    let resolver_probe = std::net::UdpSocket::bind("0.0.0.0:0").and_then(|s| {
        s.set_read_timeout(Some(Duration::from_secs(2)))?;
        s.send_to(&dns_query(), "9.9.9.9:53")
    });
    println!("udp dns probe: {resolver_probe:?}");
    while Instant::now() < until {
        std::thread::sleep(Duration::from_millis(250));
    }
    super::set_mode(super::Mode::Everyday, false, None).unwrap();
    let st = monitor.lab_status();
    println!(
        "interface {:?} retained {} tapped {} decoded {} malformed {} queue drops {} capture drops {:?}/{:?}",
        st.interface, st.retained_packets, st.tapped, st.decoded, st.malformed, st.queue_dropped, st.capture_dropped_adapter, st.capture_dropped_buffer
    );
    let count = |f: &str| monitor.lab_packets(&super::PacketQuery { filter: f.into(), limit: 5, ..Default::default() }).unwrap();
    for f in ["dns", "tls", "quic", "udp", "tcp.syn", "note == retransmission", "app ~ curl"] {
        let p = count(f);
        println!("{f:<26} {:>6} e.g. {:?}", p.total, p.rows.first().map(|r| (&r.protocol, &r.info, &r.app)));
    }
    let flows = monitor.lab_flows();
    for f in flows.iter().filter(|f| f.tcp.as_ref().is_some_and(|t| t.handshake_rtt_us.is_some())).take(3) {
        println!("flow {} rtt {:?} state {:?}", f.id, f.tcp.as_ref().and_then(|t| t.handshake_rtt_us), f.tcp.as_ref().map(|t| t.state));
    }
    assert!(st.retained_packets > 0);
    assert!(count("dns").total + count("tls").total > 0);
}

// --- stabilization rc.4: the capture filter fails closed ---

fn eth_frame() -> Vec<u8> {
    // Ethernet + IPv4 + UDP to port 53
    let mut f = vec![0u8; 14 + 20 + 8];
    f[12] = 0x08; // IPv4
    f[14] = 0x45;
    f[16] = 0;
    f[17] = 28;
    f[22] = 64;
    f[23] = 17; // UDP
    f[14 + 20 + 2] = 0;
    f[14 + 20 + 3] = 53;
    f[14 + 20 + 5] = 8;
    f
}

#[test]
fn a_filter_that_cannot_be_applied_to_an_adapter_discards_its_frames() {
    let mut cache = None;
    // compiles for Ethernet, keeps and rejects as asked
    assert_eq!(super::admit(&mut cache, Some("udp port 53"), DLT_EN10MB, &eth_frame()), super::Admit::Keep);
    assert_eq!(super::admit(&mut cache, Some("udp port 80"), DLT_EN10MB, &eth_frame()), super::Admit::Keep, "cached per link type until the filter changes");
    let mut cache = None;
    assert_eq!(super::admit(&mut cache, Some("udp port 80"), DLT_EN10MB, &eth_frame()), super::Admit::FilteredOut);
    // the adapter changes to one where the expression means nothing (no Ethernet header):
    // nothing passes unfiltered
    let raw = &eth_frame()[14..];
    let got = super::admit(&mut cache, Some("ether host 00:11:22:33:44:55"), DLT_RAW, raw);
    assert!(matches!(got, super::Admit::Blocked(_)), "{got:?}");
    let got = super::admit(&mut cache, Some("ether host 00:11:22:33:44:55"), DLT_RAW, raw);
    assert!(matches!(got, super::Admit::Blocked(_)), "still blocked, from the cache: {got:?}");
    // no filter requested: everything is kept
    assert_eq!(super::admit(&mut None, None, DLT_RAW, raw), super::Admit::Keep);
}

// --- stabilization rc.4: malformed input never panics (debug builds check overflow) ---

#[test]
fn malformed_frames_never_panic_the_decoder() {
    // deterministic: the same inputs on every run and platform
    let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut next = move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    let mut quic = vec![0xc0, 0, 0, 0, 1, 8];
    quic.extend_from_slice(&[0x11; 8]);
    quic.extend_from_slice(&[0, 0x40, 0x40]);
    quic.extend_from_slice(&crypto_frame());
    let seeds: Vec<Vec<u8>> = vec![
        tcp4(true, 1, Some(1), "PA", 100, &client_hello_record()),
        tcp4_syn_with_options(),
        vlan_udp4(&dns_query()),
        udp4(5353, 53, &dns_response()),
        udp6(5000, 443, &quic),
        icmp4_echo(),
        icmp6_echo(),
    ];
    let links = [decode::DLT_EN10MB, decode::DLT_RAW, decode::DLT_NULL, decode::DLT_LOOP, decode::DLT_LINUX_SLL, decode::DLT_LINUX_SLL2, decode::DLT_IPV4, decode::DLT_IPV6, 9999];
    let mut records = Vec::new();
    for i in 0..60_000u32 {
        let seed = &seeds[i as usize % seeds.len()];
        let mut f = seed.clone();
        match next() % 4 {
            0 => f.truncate(usize::try_from(next() % (f.len() as u64 + 1)).unwrap()),
            1 => {
                for _ in 0..1 + next() % 8 {
                    let at = usize::try_from(next() % f.len() as u64).unwrap();
                    f[at] = u8::try_from(next() & 0xff).unwrap();
                }
            }
            2 => f = (0..next() % 200).map(|_| u8::try_from(next() & 0xff).unwrap()).collect(),
            _ => {
                // lengths that claim more than is there
                for at in [16usize, 17, 38, 39, 54, 55] {
                    if at < f.len() {
                        f[at] = 0xff;
                    }
                }
            }
        }
        let link = links[usize::try_from(next() % links.len() as u64).unwrap()];
        let wire = u32::try_from(f.len()).unwrap().saturating_add(u32::try_from(next() % 3).unwrap() * 700);
        let d = decode::decode(&f, wire, link);
        let r = Record::new(i64::from(i), wire, &f, link, d);
        if records.len() < 2_000 {
            records.push(r);
        }
    }
    // the derived analysis also takes malformed records
    let _ = analysis::analyze(records.iter());
}

/// Complete packets in all segments, and whether every file ends exactly after one.
fn recorded(captures: &Path) -> (usize, bool) {
    let (mut packets, mut whole) = (0, true);
    for s in capture::segments(captures) {
        let bytes = std::fs::read(capture::segment_path(captures, &s.name).unwrap()).unwrap();
        let mut at = 24;
        while at + 16 <= bytes.len() {
            at += 16 + u32::from_le_bytes(bytes[at + 8..at + 12].try_into().unwrap()) as usize;
            packets += usize::from(at <= bytes.len());
        }
        whole &= at == bytes.len();
    }
    (packets, whole)
}

#[test]
fn stop_writes_out_the_buffer() {
    let t = TempDir::new("finish");
    let mut r = recorder(&t.0, &plenty());
    write_kib(&mut r, 100, Instant::now());
    let written = r.status().packets_written as usize;
    assert_eq!(recorded(&t.0.join("captures")).0, 0, "still buffered");
    r.stop("test").unwrap();
    assert_eq!(recorded(&t.0.join("captures")), (written, true));
}

#[test]
fn failed_stop_is_reported_keeps_the_packets_and_can_be_retried() {
    let t = TempDir::new("retry");
    let mut r = recorder(&t.0, &plenty());
    write_kib(&mut r, 100, Instant::now());
    let written = r.status().packets_written as usize;
    r.refuse_writes(true);
    assert!(r.stop("Stopped by you").unwrap_err().contains("can't be written"));
    assert!(!r.is_recording());
    let why = r.status().stop_reason.unwrap();
    assert!(why.starts_with("Stopped by you") && why.contains("keeps trying"), "{why}");
    assert!(r.stop("again").is_err(), "still failing");
    r.refuse_writes(false);
    r.stop("again").unwrap();
    assert_eq!(r.status().stop_reason.as_deref(), Some("Stopped by you"));
    assert_eq!(recorded(&t.0.join("captures")), (written, true));
}

#[test]
fn write_failure_while_recording_leaves_only_whole_packets() {
    let t = TempDir::new("partial");
    let mut r = recorder(&t.0, &plenty());
    let now = Instant::now();
    write_kib(&mut r, 100, now);
    r.refuse_writes(true);
    write_kib(&mut r, 400, now); // more than the buffer holds
    assert!(!r.is_recording(), "a failed write stops the recording");
    let kept = r.status().packets_written as usize;
    r.refuse_writes(false);
    r.stop("again").unwrap();
    assert_eq!(recorded(&t.0.join("captures")), (kept, true));
}

/// The whole path, on the process-wide Laboratory: capture thread -> queue -> decoder -> file.
#[test]
fn finishing_waits_for_queued_packets_and_reports_failure() {
    let t = TempDir::new("global");
    let caps = t.0.join("captures");
    super::init(Some(t.0.clone()));
    let frame = tcp4(true, 1, Some(1), "P", 500, &[0x55; 1000]);
    let len = frame.len() as u32;
    let send = |n: usize| {
        for i in 0..n {
            let ts = libc::timeval { tv_sec: 1_700_000_000, tv_usec: i as _ };
            super::tap(&pcap::PacketHeader { ts, caplen: len, len }, &frame, LinkType::Ethernet(pcap::Linktype::ETHERNET));
        }
    };
    super::finish_recording("nothing to finish").unwrap();
    super::set_mode(super::Mode::Full, true, Some(limits())).unwrap();
    send(300);
    super::finish_recording("Stopped: Trinetra closed").unwrap();
    assert_eq!(recorded(&caps), (300, true));
    assert!(super::lock(&super::lab().control).recorder.is_none());

    // the file refuses the end of the recording: reported, and nothing is given up
    super::set_mode(super::Mode::Full, true, Some(limits())).unwrap();
    send(1);
    while super::lock(&super::lab().control).recorder.as_ref().unwrap().active_path().is_none() {
        std::thread::sleep(Duration::from_millis(5));
    }
    super::lock(&super::lab().control).recorder.as_mut().unwrap().refuse_writes(true);
    send(50);
    super::finish_recording("Stopped: Trinetra closed").unwrap_err();
    super::set_mode(super::Mode::Everyday, false, None).unwrap_err();
    super::set_mode(super::Mode::Full, true, Some(limits())).unwrap_err();
    super::lock(&super::lab().control).recorder.as_mut().unwrap().refuse_writes(false);
    super::finish_recording("Stopped: Trinetra closed").unwrap();
    assert_eq!(recorded(&caps), (351, true));
    super::init(None);
}
