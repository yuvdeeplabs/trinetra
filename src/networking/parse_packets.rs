//! `pcap`-based capture backend

use crate::gui::types::filters::Filters;
use crate::location;
use crate::mmdb::types::mmdb_reader::MmdbReaders;
use crate::networking::capture::{
    AddressesResolutionState, BackendTrafficMessage, maybe_send_tick, spawn_reverse_dns_pool,
};
use crate::networking::manage_packets::{modify_or_insert_in_map, update_connection_stats};
use crate::networking::types::address_port_pair::AddressPortPair;
use crate::networking::types::capture_context::{CaptureContext, CaptureSource, CaptureType};
use crate::networking::types::dropped_packets::DroppedPackets;
use crate::networking::types::info_traffic::InfoTraffic;
use crate::networking::types::ip_blacklist::IpBlacklist;
use crate::networking::types::message_type::MessageType;
use crate::utils::error_logger::{ErrorLogger, Location};
use crate::utils::types::timestamp::Timestamp;
use async_channel::Sender;
use pcap::{Packet, PacketHeader};
use sniffnet_packet_parser::ParsedPacket;
use std::thread;
use std::time::{Duration, Instant};
use tokio::sync::broadcast::Receiver;

/// The calling thread enters a loop in which it waits for network packets
#[allow(clippy::too_many_lines, clippy::too_many_arguments)]
pub fn parse_packets(
    cap_id: usize,
    mut cs: CaptureSource,
    mmdb_readers: &MmdbReaders,
    ip_blacklist: &IpBlacklist,
    capture_context: CaptureContext,
    filters: Filters,
    tx: &Sender<BackendTrafficMessage>,
    freeze_rxs: (Receiver<()>, Receiver<()>),
) {
    let (mut freeze_rx, mut freeze_rx_2) = freeze_rxs;

    let Some(link_type) = capture_context.link_type() else {
        return;
    };
    if !link_type.is_supported() {
        return;
    }

    let (Some(cap), mut savefile) = capture_context.consume() else {
        return;
    };

    let mut info_traffic_msg = InfoTraffic::default();

    let mut resolutions_state = spawn_reverse_dns_pool(mmdb_readers);

    // instant of the first parsed packet plus multiples of 1 second (only used in live captures)
    let mut first_packet_ticks = None;

    // at most 10,000 packets wait here: a live batch holds up to MAX_BATCH, an offline one a single packet
    let waiting = if matches!(cap, CaptureType::Live(_)) { 10_000 / MAX_BATCH } else { 10_000 };
    let (pcap_tx, pcap_rx) = std::sync::mpsc::sync_channel(waiting);
    let mut watch = AddressWatch::new();
    let _ = thread::Builder::new()
        .name("thread_packet_stream".to_string())
        .spawn(move || packet_stream(cap, &pcap_tx, &mut freeze_rx_2, &filters))
        .log_err(location!());

    loop {
        // check if we need to freeze the parsing
        if freeze_rx.try_recv().is_ok() {
            // wait until unfreeze
            let _ = freeze_rx.blocking_recv();
            // reset the first packet ticks
            first_packet_ticks = Some(Instant::now());
        }

        let Batch { packets, end, stats } = pcap_rx
            .recv_timeout(Duration::from_millis(150))
            .unwrap_or_default();

        if tx.is_closed() {
            return;
        }

        // cumulative counters: the newest reading is the whole truth
        if let Some(stats) = stats {
            info_traffic_msg.dropped_packets = Some(DroppedPackets::from_pcap_stats(&stats));
        }

        let mut packets = packets.into_iter();
        // at least once, also without packets; otherwise before each packet
        loop {
            if matches!(cs, CaptureSource::Device(_))
                && maybe_send_tick(
                    cap_id,
                    &mut info_traffic_msg,
                    &mut first_packet_ticks,
                    tx,
                    &mut resolutions_state,
                )
                && watch.due(Instant::now())
            {
                let known = |cs: &CaptureSource| -> Vec<_> {
                    cs.get_addresses().iter().map(|a| (a.addr, a.netmask, a.broadcast_addr, a.dst_addr)).collect()
                };
                let before = known(&cs);
                cs.set_addresses();
                watch.refreshed(Instant::now(), known(&cs) != before);
            }
            let Some(packet) = packets.next() else { break };
            // Packet Laboratory tap: bounded, never blocks (see backend::packets)
            if matches!(cs, CaptureSource::Device(_)) {
                crate::backend::packets::tap(&packet.header, &packet.data, link_type);
            }
            if let Some(parsed) = ParsedPacket::from_bytes(&packet.data, link_type) {
                // AI activity engine tap: bounded header copy, never blocks (see backend::ai)
                #[cfg(feature = "ai")]
                if matches!(cs, CaptureSource::Device(_)) {
                    let src = parsed.net_info.src_ip;
                    crate::backend::ai::tap(
                        &packet.header,
                        &packet.data,
                        crate::backend::packets::link_dlt(link_type),
                        cs.get_addresses().iter().any(|a| a.addr == src),
                    );
                }
                #[allow(clippy::useless_conversion)]
                let secs = i64::from(packet.header.ts.tv_sec);
                #[allow(clippy::useless_conversion)]
                let usecs = i64::from(packet.header.ts.tv_usec);
                let next_packet_timestamp = Timestamp::new(secs, usecs);

                if matches!(cs, CaptureSource::File(_)) {
                    maybe_send_tick_import_pcap(
                        cap_id,
                        &mut info_traffic_msg,
                        next_packet_timestamp,
                        tx,
                        &mut resolutions_state,
                    );
                } else if first_packet_ticks.is_none() {
                    first_packet_ticks = Some(Instant::now());
                }

                info_traffic_msg.last_packet_timestamp = next_packet_timestamp;

                let bytes = parsed.bytes_count() as u128;
                let mac_addresses = (parsed.link_info.src_mac, parsed.link_info.dst_mac);
                let message_type = MessageType::from_parsed_packet(&parsed);
                let vlan_id = parsed.link_info.vlan_id;

                let key = AddressPortPair::from_parsed_packet(&parsed);
                if matches!(cs, CaptureSource::Device(_)) && is_foreign(&key, cs.get_addresses()) {
                    watch.unknown = true;
                }

                // save this packet to PCAP file
                if let Some(file) = savefile.as_mut() {
                    file.write(&Packet {
                        header: &packet.header,
                        data: &packet.data,
                    });
                }

                // update the map
                let (traffic_direction, service) = modify_or_insert_in_map(
                    &mut info_traffic_msg,
                    &key,
                    cs.get_addresses(),
                    mac_addresses,
                    message_type,
                    vlan_id,
                    1,
                    bytes,
                    ip_blacklist,
                    None,
                    None,
                );

                update_connection_stats(
                    &mut info_traffic_msg,
                    &mut resolutions_state,
                    &key,
                    cs.get_addresses(),
                    1,
                    bytes,
                    traffic_direction,
                    service,
                );
            }
        }

        if end {
            // send a message including data from the last interval (only happens in offline captures)
            let _ = tx.send_blocking(BackendTrafficMessage::TickRun(
                cap_id,
                info_traffic_msg,
                resolutions_state.new_hosts_to_send(),
                true,
            ));
            // wait until there is still some IP address waiting for resolution
            let mut pending_hosts = Vec::new();
            while !resolutions_state.addresses_waiting_resolution.is_empty() {
                pending_hosts.extend(resolutions_state.new_hosts_to_send());
                thread::sleep(Duration::from_secs(1));
            }
            // send one last message including all pending hosts
            let _ = tx.send_blocking(BackendTrafficMessage::PendingHosts(cap_id, pending_hosts));
            return;
        }
    }
}

/// The adapter's addresses are read again this often (listing adapters takes the driver 15 ms or more).
const ADDRESSES_EVERY: Duration = Duration::from_secs(15);
/// The same, while packets that aren't ours keep coming and reading again changed nothing.
const ADDRESSES_RETRY: Duration = Duration::from_secs(10);

/// Decides when to read the adapter's addresses again. A packet between two unknown addresses means
/// they probably changed (the capture isn't promiscuous): then at the next tick, within a second.
/// Longest delay: [`ADDRESSES_RETRY`] and a tick, when such packets just turned out to be someone else's.
struct AddressWatch {
    read: Instant,
    /// A packet belonged to none of the known addresses
    unknown: bool,
    /// Reading because of such a packet changed nothing
    fruitless: bool,
}

impl AddressWatch {
    fn new() -> Self {
        Self { read: Instant::now(), unknown: false, fruitless: false }
    }

    fn due(&self, now: Instant) -> bool {
        let since = now.saturating_duration_since(self.read);
        since >= ADDRESSES_EVERY || (self.unknown && (!self.fruitless || since >= ADDRESSES_RETRY))
    }

    fn refreshed(&mut self, now: Instant, changed: bool) {
        self.fruitless = self.unknown && !changed;
        self.unknown = false;
        self.read = now;
    }
}

/// A TCP or UDP packet from one unknown address to another; broadcast and multicast say nothing.
fn is_foreign(key: &AddressPortPair, ours: &[pcap::Address]) -> bool {
    let to_many = match key.dst_ip {
        std::net::IpAddr::V4(a) => a.is_broadcast() || a.is_multicast(),
        std::net::IpAddr::V6(a) => a.is_multicast(),
    };
    key.dst_port.is_some()
        && !to_many
        && !ours.iter().any(|a| a.addr == key.src_ip || a.addr == key.dst_ip || a.broadcast_addr == Some(key.dst_ip))
}

/// Used only by PCAP import
fn maybe_send_tick_import_pcap(
    cap_id: usize,
    info_traffic_msg: &mut InfoTraffic,
    next_packet_timestamp: Timestamp,
    tx: &Sender<BackendTrafficMessage>,
    resolutions_state: &mut AddressesResolutionState,
) {
    if info_traffic_msg.last_packet_timestamp == Timestamp::default() {
        info_traffic_msg.last_packet_timestamp = next_packet_timestamp;
    }
    if info_traffic_msg.last_packet_timestamp.secs() < next_packet_timestamp.secs() {
        let diff_secs =
            next_packet_timestamp.secs() - info_traffic_msg.last_packet_timestamp.secs();
        let _ = tx.send_blocking(BackendTrafficMessage::TickRun(
            cap_id,
            info_traffic_msg.take_but_leave_something(),
            resolutions_state.new_hosts_to_send(),
            false,
        ));
        if diff_secs > 1 {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let _ = tx.send_blocking(BackendTrafficMessage::OfflineGap(
                cap_id,
                diff_secs as u32 - 1,
            ));
        }
    }
}

/// Packets read from the driver at once, at most.
const MAX_BATCH: usize = 1_000;

/// What the driver handed over in one call: possibly nothing, when its wait timed out.
#[derive(Default)]
struct Batch {
    packets: Vec<PacketOwned>,
    /// The capture file ended
    end: bool,
    stats: Option<pcap::Stat>,
}

fn packet_stream(
    mut cap: CaptureType,
    tx: &std::sync::mpsc::SyncSender<Batch>,
    freeze_rx: &mut Receiver<()>,
    filters: &Filters,
) {
    loop {
        // check if we need to freeze the parsing
        if freeze_rx.try_recv().is_ok() {
            // pause the capture
            cap.pause();
            // wait until unfreeze
            let _ = freeze_rx.blocking_recv();
            // resume the capture
            cap.resume(filters);
        }

        let mut batch = Batch::default();
        let result = cap.read(MAX_BATCH, |p| {
            batch.packets.push(PacketOwned { header: *p.header, data: p.data.into() });
        });
        batch.end = result == Err(pcap::Error::NoMorePackets);
        batch.stats = cap.stats().ok();
        if tx.send(batch).is_err() {
            return;
        }
        // e.g. the adapter is gone: don't spin until someone ends this capture
        if result.is_err_and(|e| !matches!(e, pcap::Error::NoMorePackets | pcap::Error::TimeoutExpired)) {
            thread::sleep(Duration::from_millis(150));
        }
    }
}

struct PacketOwned {
    header: PacketHeader,
    data: Box<[u8]>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Protocol;
    use std::net::IpAddr;

    #[test]
    fn addresses_are_read_again_when_needed() {
        let t = Instant::now();
        let s = Duration::from_secs;
        let mut w = AddressWatch { read: t, unknown: false, fruitless: false };
        assert!(!w.due(t + s(14)));
        assert!(w.due(t + s(15)));
        // an unknown packet: at once
        w.unknown = true;
        assert!(w.due(t + s(1)));
        w.refreshed(t + s(1), true);
        assert!(!w.due(t + s(2)));
        w.unknown = true;
        assert!(w.due(t + s(2)));
        // someone else's packets: not every second
        w.refreshed(t + s(2), false);
        w.unknown = true;
        assert!(!w.due(t + s(11)));
        assert!(w.due(t + s(12)));
        // a regular reading forgets that
        w.unknown = false;
        w.refreshed(t + s(17), false);
        w.unknown = true;
        assert!(w.due(t + s(18)));
    }

    #[test]
    fn only_unicast_between_strangers_is_foreign() {
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        let ours = [pcap::Address { addr: ip("192.0.2.5"), netmask: None, broadcast_addr: Some(ip("192.0.2.255")), dst_addr: None }];
        let foreign = |from: &str, to: &str, port: Option<u16>| {
            is_foreign(&AddressPortPair::new(ip(from), port, ip(to), port, Protocol::Udp), &ours)
        };
        assert!(foreign("192.0.2.9", "198.51.100.1", Some(1)));
        assert!(foreign("2001:db8::1", "2001:db8::2", Some(1)));
        assert!(!foreign("192.0.2.5", "198.51.100.1", Some(1)));
        assert!(!foreign("198.51.100.1", "192.0.2.5", Some(1)));
        assert!(!foreign("192.0.2.9", "192.0.2.255", Some(1)));
        assert!(!foreign("192.0.2.9", "224.0.0.251", Some(1)));
        assert!(!foreign("192.0.2.9", "198.51.100.1", None));
    }
}
