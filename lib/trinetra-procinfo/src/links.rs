//! Matching both ends of loopback / same-host TCP connections (pure, over table rows).
use serde::Serialize;
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TcpState {
    Listen,
    Established,
    Other,
}

/// One row of the OS's TCP table.
#[derive(Clone, Copy, Debug)]
pub struct TcpRow {
    pub local: SocketAddr,
    pub remote: SocketAddr,
    pub state: TcpState,
    pub pid: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalLink {
    pub client_pid: u32,
    pub client_port: u16,
    pub server_pid: u32,
    pub server_port: u16,
    pub server_addr: IpAddr,
    pub state: String,
}

/// Client and server of every established connection that has both ends in `rows`. The server
/// is the end whose local address is listened on: by its own process, or else by any process
/// (a listener that handed the socket to a worker). Ambiguous connections are left out.
#[must_use]
pub fn match_links(rows: &[TcpRow]) -> Vec<LocalLink> {
    let canon = |a: SocketAddr| SocketAddr::new(a.ip().to_canonical(), a.port());
    let mut listeners: HashMap<u16, Vec<(IpAddr, u32)>> = HashMap::new();
    let mut conns: HashMap<(SocketAddr, SocketAddr), Vec<u32>> = HashMap::new();
    for r in rows {
        match r.state {
            // the address as the table has it: `::` must stay distinct from `0.0.0.0`
            TcpState::Listen => listeners.entry(r.local.port()).or_default().push((r.local.ip(), r.pid)),
            TcpState::Established => conns.entry((canon(r.local), canon(r.remote))).or_default().push(r.pid),
            TcpState::Other => {}
        }
    }
    let listens = |a: SocketAddr, pid: Option<u32>| {
        listeners.get(&a.port()).is_some_and(|l| {
            l.iter().any(|&(ip, owner)| {
                let covers = match ip {
                    // `::` also accepts IPv4 on a dual-stack socket; the table does not say which
                    IpAddr::V6(v) if v.is_unspecified() => true,
                    IpAddr::V4(v) if v.is_unspecified() => a.is_ipv4(),
                    _ => ip.to_canonical() == a.ip(),
                };
                covers && pid.is_none_or(|p| p == owner)
            })
        })
    };
    let mut out = Vec::new();
    for (&(local, remote), pids) in &conns {
        let Some(peer) = conns.get(&(remote, local)) else { continue };
        let (&[server_pid], &[client_pid]) = (pids.as_slice(), peer.as_slice()) else { continue };
        let (mut here, mut there) = (listens(local, Some(server_pid)), listens(remote, Some(client_pid)));
        if !here && !there {
            (here, there) = (listens(local, None), listens(remote, None));
        }
        // each connection is visited from both ends; emit it from the server's end only
        if here && !there {
            out.push(LocalLink {
                client_pid,
                client_port: remote.port(),
                server_pid,
                server_port: local.port(),
                server_addr: local.ip(),
                state: "established".to_owned(),
            });
        }
    }
    out.sort_by_key(|l| (l.server_port, l.client_port, l.server_pid));
    out
}

/// Parses `/proc/net/tcp` or `tcp6` into rows with the socket inode (Linux).
#[cfg(any(target_os = "linux", test))]
pub(crate) fn parse_proc_net(text: &str) -> Vec<(TcpRow, u64)> {
    fn addr(s: &str) -> Option<SocketAddr> {
        let (ip, port) = s.split_once(':')?;
        let port = u16::from_str_radix(port, 16).ok()?;
        // the address is printed as native-endian 32-bit words
        let word = |i: usize| u32::from_str_radix(ip.get(i * 8..i * 8 + 8)?, 16).ok().map(u32::to_ne_bytes);
        let ip = match ip.len() {
            8 => IpAddr::from(word(0)?),
            32 => {
                let mut b = [0u8; 16];
                for i in 0..4 {
                    b[i * 4..i * 4 + 4].copy_from_slice(&word(i)?);
                }
                IpAddr::from(b)
            }
            _ => return None,
        };
        Some(SocketAddr::new(ip, port))
    }
    text.lines()
        .skip(1)
        .filter_map(|line| {
            let f: Vec<&str> = line.split_whitespace().collect();
            let state = match *f.get(3)? {
                "0A" => TcpState::Listen,
                "01" => TcpState::Established,
                _ => TcpState::Other,
            };
            Some((TcpRow { local: addr(f.get(1)?)?, remote: addr(f.get(2)?)?, state, pid: 0 }, f.get(9)?.parse().ok()?))
        })
        .collect()
}
