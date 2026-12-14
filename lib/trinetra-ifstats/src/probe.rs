//! Lightweight reachability probes without privileges: one ICMP echo, the default gateway.
//!
//! - Windows: `IcmpSendEcho` (the API `ping.exe` uses; no administrator rights) and `GetBestRoute`
//!   (asks the routing table which next hop a destination would use; sends nothing).
//! - Linux and macOS: an ICMP datagram socket (unprivileged "ping socket"; Linux allows it for the
//!   groups in `net.ipv4.ping_group_range`), and the kernel routing table.
//!
//! The round trip is timed here with a monotonic clock (Windows reports whole milliseconds only).

use std::net::{IpAddr, Ipv4Addr};
use std::time::Duration;

/// Outcome of one echo request.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Echo {
    /// A reply arrived after this long
    Reply(Duration),
    /// No reply before the timeout (lost, or ICMP filtered on the way)
    Timeout,
    /// A router answered that the destination can't be reached
    Unreachable,
    /// This program may not send ICMP here (no unprivileged ICMP on this system)
    NotPermitted,
}

/// Sends one ICMP echo request to `ip` and waits at most `timeout` for the reply. IPv4 only.
///
/// # Errors
/// When the request could not be sent (no ICMP facility, invalid address).
pub fn echo(ip: Ipv4Addr, timeout: Duration) -> Result<Echo, String> {
    imp::echo(ip, timeout)
}

/// The next hop the routing table would use for the internet (the default gateway), IPv4.
#[must_use]
pub fn default_gateway() -> Option<IpAddr> {
    imp::default_gateway()
}

#[cfg(windows)]
mod imp {
    use super::Echo;
    use std::net::{IpAddr, Ipv4Addr};
    use std::time::{Duration, Instant};
    use windows::Win32::NetworkManagement::IpHelper::{GetBestRoute, ICMP_ECHO_REPLY, IcmpCloseHandle, IcmpCreateFile, IcmpSendEcho, MIB_IPFORWARDROW};

    // IP_STATUS values (ipexport.h)
    const IP_SUCCESS: u32 = 0;
    const IP_DEST_NET_UNREACHABLE: u32 = 11002;
    const IP_DEST_HOST_UNREACHABLE: u32 = 11003;
    const IP_DEST_PROT_UNREACHABLE: u32 = 11004;
    const IP_DEST_PORT_UNREACHABLE: u32 = 11005;
    const IP_REQ_TIMED_OUT: u32 = 11010;

    pub fn echo(ip: Ipv4Addr, timeout: Duration) -> Result<Echo, String> {
        // SAFETY: no arguments; the handle is closed below on every path
        let h = unsafe { IcmpCreateFile() }.map_err(|e| format!("IcmpCreateFile: {e}"))?;
        let payload = [0x54u8; 32];
        // reply buffer: one ICMP_ECHO_REPLY + the echoed data + 8 bytes for an ICMP error (documented size)
        let mut buf = vec![0u64; (std::mem::size_of::<ICMP_ECHO_REPLY>() + payload.len() + 8 + 64).div_ceil(8)];
        let ms = u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX).max(1);
        let t0 = Instant::now();
        // SAFETY: `h` is a live ICMP handle; `payload` and `buf` are owned buffers of the sizes
        // passed, `buf` is 8-byte aligned for ICMP_ECHO_REPLY and outlives the synchronous call.
        // The address is in network byte order, as the API requires.
        let n = unsafe {
            IcmpSendEcho(
                h,
                u32::from_ne_bytes(ip.octets()),
                payload.as_ptr().cast(),
                payload.len() as u16,
                None,
                buf.as_mut_ptr().cast(),
                u32::try_from(buf.len() * 8).unwrap_or(0),
                ms,
            )
        };
        let rtt = t0.elapsed();
        // SAFETY: closes the handle created above, exactly once
        let _ = unsafe { IcmpCloseHandle(h) };
        if n == 0 {
            // no reply at all: the reason is in the thread's last error (an IP_STATUS code)
            let code = std::io::Error::last_os_error().raw_os_error().and_then(|c| u32::try_from(c).ok()).unwrap_or(0);
            return match code {
                IP_REQ_TIMED_OUT => Ok(Echo::Timeout),
                IP_DEST_NET_UNREACHABLE | IP_DEST_HOST_UNREACHABLE | IP_DEST_PROT_UNREACHABLE | IP_DEST_PORT_UNREACHABLE => Ok(Echo::Unreachable),
                // the request was not sent or not answered in time; the code says which
                c if rtt + Duration::from_millis(20) >= timeout => {
                    let _ = c;
                    Ok(Echo::Timeout)
                }
                c => Err(format!("ICMP echo failed (status {c})")),
            };
        }
        // SAFETY: the call returned at least one reply, written at the start of `buf` (aligned)
        let reply = unsafe { &*buf.as_ptr().cast::<ICMP_ECHO_REPLY>() };
        Ok(match reply.Status {
            IP_SUCCESS => Echo::Reply(rtt),
            IP_DEST_NET_UNREACHABLE | IP_DEST_HOST_UNREACHABLE | IP_DEST_PROT_UNREACHABLE | IP_DEST_PORT_UNREACHABLE => Echo::Unreachable,
            IP_REQ_TIMED_OUT => Echo::Timeout,
            _ => Echo::Timeout,
        })
    }

    pub fn default_gateway() -> Option<IpAddr> {
        let mut row = MIB_IPFORWARDROW::default();
        // SAFETY: `row` is a live struct of the documented type; the call only reads the routing
        // table (a public address as destination; nothing is sent)
        let r = unsafe { GetBestRoute(u32::from_ne_bytes([1, 1, 1, 1]), None, &raw mut row) };
        (r == 0 && row.dwForwardNextHop != 0).then(|| IpAddr::V4(Ipv4Addr::from(row.dwForwardNextHop.to_ne_bytes())))
    }
}

#[cfg(unix)]
mod imp {
    use super::Echo;
    use socket2::{Domain, Protocol, SockAddr, Socket, Type};
    use std::mem::MaybeUninit;
    use std::net::{IpAddr, Ipv4Addr, SocketAddrV4};
    use std::time::{Duration, Instant};

    fn checksum(b: &[u8]) -> u16 {
        let mut sum = 0u32;
        for c in b.chunks(2) {
            sum += u32::from(u16::from_be_bytes([c[0], *c.get(1).unwrap_or(&0)]));
        }
        while sum > 0xffff {
            sum = (sum & 0xffff) + (sum >> 16);
        }
        !(sum as u16)
    }

    pub fn echo(ip: Ipv4Addr, timeout: Duration) -> Result<Echo, String> {
        let sock = match Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::ICMPV4)) {
            Ok(s) => s,
            Err(e) if matches!(e.kind(), std::io::ErrorKind::PermissionDenied) || e.raw_os_error() == Some(1) || e.raw_os_error() == Some(13) => {
                return Ok(Echo::NotPermitted);
            }
            Err(e) => return Err(format!("ICMP socket: {e}")),
        };
        let seq: u16 = (std::process::id() as u16) ^ (Instant::now().elapsed().subsec_nanos() as u16);
        let mut pkt = vec![8u8, 0, 0, 0, 0x7e, 0x71, (seq >> 8) as u8, seq as u8];
        pkt.extend_from_slice(&[0x54; 32]);
        let c = checksum(&pkt);
        pkt[2..4].copy_from_slice(&c.to_be_bytes());
        let to = SockAddr::from(SocketAddrV4::new(ip, 0));
        let t0 = Instant::now();
        sock.send_to(&pkt, &to).map_err(|e| format!("ICMP send: {e}"))?;
        let mut buf = [MaybeUninit::<u8>::uninit(); 1500];
        loop {
            let left = timeout.saturating_sub(t0.elapsed());
            if left.is_zero() {
                return Ok(Echo::Timeout);
            }
            sock.set_read_timeout(Some(left)).map_err(|e| e.to_string())?;
            let n = match sock.recv(&mut buf) {
                Ok(n) => n,
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => return Ok(Echo::Timeout),
                Err(e) if e.raw_os_error() == Some(113) || e.raw_os_error() == Some(65) => return Ok(Echo::Unreachable), // EHOSTUNREACH
                Err(e) => return Err(format!("ICMP receive: {e}")),
            };
            // SAFETY: recv initialised the first `n` bytes of `buf`
            let data: Vec<u8> = buf[..n].iter().map(|b| unsafe { b.assume_init() }).collect();
            // macOS includes the IP header; Linux ping sockets deliver the ICMP message alone
            let icmp = if data.first().is_some_and(|b| b >> 4 == 4) { &data[usize::from(data[0] & 0x0f) * 4..] } else { &data[..] };
            match icmp.first() {
                Some(0) => return Ok(Echo::Reply(t0.elapsed())),
                Some(3) => return Ok(Echo::Unreachable),
                _ => {} // someone else's message: keep waiting
            }
        }
    }

    #[cfg(target_os = "linux")]
    pub fn default_gateway() -> Option<IpAddr> {
        // /proc/net/route: Iface Destination Gateway Flags RefCnt Use Metric ... (hex, host byte order)
        let t = std::fs::read_to_string("/proc/net/route").ok()?;
        t.lines()
            .skip(1)
            .filter_map(|l| {
                let f: Vec<&str> = l.split_whitespace().collect();
                (f.get(1) == Some(&"00000000")).then(|| Some((u32::from_str_radix(f.get(2)?, 16).ok()?, f.get(6)?.parse::<u32>().ok()?)))?
            })
            .filter(|(g, _)| *g != 0)
            .min_by_key(|(_, metric)| *metric)
            .map(|(g, _)| IpAddr::V4(Ipv4Addr::from(g.to_le_bytes())))
    }

    #[cfg(not(target_os = "linux"))]
    pub fn default_gateway() -> Option<IpAddr> {
        // macOS / BSD: `route -n get default` (bounded: the output is read whole and is tiny)
        let out = std::process::Command::new("/sbin/route").args(["-n", "get", "default"]).output().ok()?;
        String::from_utf8_lossy(&out.stdout).lines().find_map(|l| l.trim().strip_prefix("gateway:").and_then(|g| g.trim().parse().ok()))
    }
}

#[cfg(not(any(windows, unix)))]
mod imp {
    use super::Echo;
    use std::net::{IpAddr, Ipv4Addr};
    use std::time::Duration;
    pub fn echo(_: Ipv4Addr, _: Duration) -> Result<Echo, String> {
        Ok(Echo::NotPermitted)
    }
    pub fn default_gateway() -> Option<IpAddr> {
        None
    }
}

#[cfg(test)]
mod live {
    /// Gateway, a documentation address that never answers, and the gateway again (run on demand).
    #[test]
    #[ignore = "sends ICMP echo requests on this machine's network"]
    fn probe_live() {
        let gw = super::default_gateway();
        println!("gateway: {gw:?}");
        if let Some(std::net::IpAddr::V4(g)) = gw {
            for _ in 0..3 {
                println!("gateway echo: {:?}", super::echo(g, std::time::Duration::from_millis(1000)));
            }
        }
        let t = std::time::Instant::now();
        println!("192.0.2.1 echo: {:?} after {:?}", super::echo(std::net::Ipv4Addr::new(192, 0, 2, 1), std::time::Duration::from_millis(800)), t.elapsed());
        println!("1.1.1.1 echo: {:?}", super::echo(std::net::Ipv4Addr::new(1, 1, 1, 1), std::time::Duration::from_millis(1000)));
    }
}
