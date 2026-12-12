use super::{FlowKey, FlowTable, bucket_start};
use crate::{
    packet::{Packet, Proto},
    testutil::{client_hello, dns_message},
};
use firemage_wire_network::{NetworkEvent, NetworkEventKind, Verdict};
use std::net::{IpAddr, Ipv4Addr};

const GUEST: IpAddr = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 2));
const REMOTE: IpAddr = IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34));
const MINUTE: i64 = 60_000;

fn packet(proto: Proto, src: IpAddr, sport: u16, dst: IpAddr, dport: u16, wire_len: u32) -> Packet {
    Packet {
        proto,
        src,
        src_port: Some(sport),
        dst,
        dst_port: Some(dport),
        wire_len,
        payload_offset: 0,
    }
}

fn out(remote_port: u16) -> Packet {
    packet(Proto::Tcp, GUEST, 40000, REMOTE, remote_port, 100)
}

fn back(remote_port: u16) -> Packet {
    packet(Proto::Tcp, REMOTE, remote_port, GUEST, 40000, 60)
}

fn detail(event: &NetworkEvent, field: &str) -> Option<u64> {
    event.detail.as_ref()?.get(field)?.as_u64()
}

#[test]
fn both_directions_share_one_key() {
    let (a, from_a) = FlowKey::normalize(&out(443), GUEST, true);
    let (b, from_b) = FlowKey::normalize(&back(443), GUEST, false);
    assert_eq!(a, b);
    assert!(from_a && !from_b);
    assert_eq!((a.guest_port, a.remote_port), (Some(40000), Some(443)));
    // Neither side is the guest (e.g. a broadcast): the capture direction decides.
    let other = packet(
        Proto::Udp,
        Ipv4Addr::UNSPECIFIED.into(),
        68,
        Ipv4Addr::BROADCAST.into(),
        67,
        300,
    );
    let (key, from_guest) = FlowKey::normalize(&other, GUEST, true);
    assert!(from_guest);
    assert_eq!(key.remote, IpAddr::V4(Ipv4Addr::BROADCAST));
    assert_eq!(bucket_start(MINUTE + 59_999), MINUTE);
    assert_eq!(bucket_start(-1), -MINUTE);
}

#[test]
fn dual_family_capture_keeps_direction_and_partial_transports_unknown() {
    let guest6 = "fd70::2".parse().unwrap();
    let remote6 = "fd70::1".parse().unwrap();
    let mut table = FlowTable::new_many(vec![GUEST, guest6], true).unwrap();
    let outgoing = packet(Proto::Tcp, guest6, 41000, remote6, 443, 100);
    let incoming = packet(Proto::Tcp, remote6, 443, guest6, 41000, 80);
    table.observe(&outgoing, b"", false, 1000, 1);
    table.observe(&incoming, b"", true, 1001, 1);
    let mut fragment = outgoing;
    fragment.src_port = None;
    fragment.dst_port = None;
    table.observe(&fragment, b"", true, 1002, 1);
    table.flush(2000);
    let rows = table.take_events();
    let complete = rows.iter().find(|row| row.src_port == Some(41000)).unwrap();
    assert_eq!((complete.bytes_out, complete.bytes_in), (100, 80));
    let partial = rows.iter().find(|row| row.src_port.is_none()).unwrap();
    assert_eq!(partial.verdict, Verdict::Unknown);
}

#[test]
fn bucket_row_sums_bytes_by_direction() {
    let mut table = FlowTable::new(GUEST, true);
    table.observe(&out(443), b"", true, 1_000, 1);
    table.observe(&back(443), b"", false, 1_500, 1);
    table.observe(&out(443), b"", true, 2_000, 1);
    assert!(table.take_events().is_empty());
    table.flush(3_000);
    let events = table.take_events();
    assert_eq!(events.len(), 1);
    let row = &events[0];
    assert_eq!(row.kind, NetworkEventKind::Flow);
    assert_eq!(row.verdict, Verdict::Allowed);
    assert_eq!((row.at, row.bytes_out, row.bytes_in), (0, 200, 60));
    assert_eq!(
        (row.src, row.src_port, row.dst, row.dst_port),
        (Some(GUEST), Some(40000), Some(REMOTE), Some(443))
    );
    assert_eq!(row.duration_ms, Some(1_000));
    assert_eq!(detail(row, "packets"), Some(3));
    assert_eq!(row.proto.as_deref(), Some("tcp"));
}

#[test]
fn minute_boundary_rolls_over_and_grace_delays_expiry() {
    let mut table = FlowTable::new(GUEST, false);
    table.observe(&out(443), b"", true, 59_000, 1);
    table.observe(&out(443), b"", true, 61_000, 1);
    let events = table.take_events();
    assert_eq!(events.len(), 1, "first minute emitted on rollover");
    assert_eq!(events[0].at, 0);
    assert_eq!(events[0].verdict, Verdict::Unknown);
    table.expire(2 * MINUTE + 4_999);
    assert!(table.take_events().is_empty(), "inside grace");
    table.expire(2 * MINUTE + 5_000);
    let events = table.take_events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].at, MINUTE);
    assert!(table.is_empty());
}

#[test]
fn eviction_takes_closed_buckets_then_least_recent() {
    let mut table = FlowTable::with_capacity(GUEST, true, 2);
    table.observe(&out(1), b"", true, 0, 1);
    table.observe(&out(2), b"", true, 1_000, 1);
    table.observe(&out(1), b"", true, 2_000, 1);
    // Both are closed now; the least recently updated (port 2) goes first.
    table.observe(&out(3), b"", true, MINUTE + 500, 1);
    table.observe(&out(4), b"", true, MINUTE + 600, 1);
    let evicted: Vec<_> = table
        .take_events()
        .iter()
        .map(|e| e.dst_port.unwrap())
        .collect();
    assert_eq!(evicted, vec![2, 1]);
    table.observe(&out(3), b"", true, MINUTE + 700, 1);
    table.observe(&out(5), b"", true, MINUTE + 800, 1);
    let evicted: Vec<_> = table
        .take_events()
        .iter()
        .map(|e| e.dst_port.unwrap())
        .collect();
    assert_eq!(evicted, vec![4]);
    assert_eq!(table.len(), 2);
}

#[test]
fn denied_only_is_a_drop_row_and_mixed_keeps_a_count() {
    let mut table = FlowTable::new(GUEST, true);
    table.observe_denied(&out(25), b"", true, 1_000);
    table.observe_denied(&out(25), b"", true, 1_200);
    table.observe_denied(&back(9_999), b"", false, 1_300);
    table.observe(&out(443), b"", true, 1_000, 1);
    table.observe(&out(443), b"", true, 1_100, 1);
    table.observe_denied(&out(443), b"", true, 1_100);
    table.flush(2_000);
    let events = table.take_events();
    let smtp = events.iter().find(|e| e.dst_port == Some(25)).unwrap();
    assert_eq!(
        (smtp.kind, smtp.verdict),
        (NetworkEventKind::Drop, Verdict::Denied)
    );
    assert_eq!((smtp.bytes_out, smtp.bytes_in), (200, 0));
    assert_eq!(detail(smtp, "packets"), Some(2));
    let inbound = events.iter().find(|e| e.dst_port == Some(9_999)).unwrap();
    assert_eq!(
        (inbound.kind, inbound.bytes_in),
        (NetworkEventKind::Drop, 60)
    );
    let https = events.iter().find(|e| e.dst_port == Some(443)).unwrap();
    assert_eq!(
        (https.kind, https.verdict),
        (NetworkEventKind::Flow, Verdict::Allowed)
    );
    assert_eq!(detail(https, "denied_packets"), Some(1));
    assert_eq!(detail(https, "packets"), Some(2));
}

#[test]
fn wire_packets_all_denied_is_still_a_drop() {
    let mut table = FlowTable::new(GUEST, true);
    table.observe(&out(25), b"", true, 1_000, 1);
    table.observe_denied(&out(25), b"", true, 1_001);
    table.flush(2_000);
    let events = table.take_events();
    assert_eq!(events[0].kind, NetworkEventKind::Drop);
}

#[test]
fn decoders_fill_host_and_survive_rollover() {
    let mut table = FlowTable::new(GUEST, true);
    let hello = client_hello(Some("api.example.com"), &["h2"]);
    table.observe(&out(443), &hello, true, 1_000, 1);
    table.observe(&out(443), b"", true, MINUTE + 1, 1);
    let first = table.take_events().remove(0);
    assert_eq!(first.host.as_deref(), Some("api.example.com"));
    assert_eq!(
        first.detail.as_ref().unwrap()["alpn"],
        serde_json::json!(["h2"])
    );
    table.flush(MINUTE + 2);
    let second = table.take_events().remove(0);
    assert_eq!(second.host.as_deref(), Some("api.example.com"));

    let mut table = FlowTable::new(GUEST, true);
    table.observe(
        &out(8080),
        b"GET /health HTTP/1.1\r\nHost: svc.internal\r\n\r\n",
        true,
        0,
        1,
    );
    let quic = packet(Proto::Udp, GUEST, 5000, REMOTE, 443, 1200);
    table.observe(&quic, b"\xc0", true, 0, 1);
    table.flush(1);
    let events = table.take_events();
    let http = events.iter().find(|e| e.dst_port == Some(8080)).unwrap();
    assert_eq!(
        (
            http.method.as_deref(),
            http.path.as_deref(),
            http.host.as_deref()
        ),
        (Some("GET"), Some("/health"), Some("svc.internal"))
    );
    let quic = events
        .iter()
        .find(|e| e.proto.as_deref() == Some("udp"))
        .unwrap();
    assert_eq!(quic.detail.as_ref().unwrap()["proto_guess"], "quic");
}

#[test]
fn dns_rows_pair_query_with_response_or_time_out() {
    let mut table = FlowTable::new(GUEST, true);
    let query = packet(Proto::Udp, GUEST, 5353, REMOTE, 53, 80);
    let answer = packet(Proto::Udp, REMOTE, 53, GUEST, 5353, 120);
    table.observe(
        &query,
        &dns_message(7, 0x0100, "example.com", 1, 0),
        true,
        1_000,
        1,
    );
    assert!(
        table.take_events().is_empty(),
        "query waits for its response"
    );
    table.observe(
        &answer,
        &dns_message(7, 0x8180, "example.com", 1, 2),
        false,
        1_030,
        1,
    );
    let events = table.take_events();
    assert_eq!(events.len(), 1);
    let dns = &events[0];
    assert_eq!(
        (dns.kind, dns.at, dns.duration_ms),
        (NetworkEventKind::Dns, 1_000, Some(30))
    );
    assert_eq!(dns.host.as_deref(), Some("example.com"));
    let detail = dns.detail.as_ref().unwrap();
    assert_eq!(
        (
            detail["qtype"].as_str(),
            detail["rcode"].as_u64(),
            detail["answers"].as_u64()
        ),
        (Some("A"), Some(0), Some(2))
    );

    table.observe(
        &query,
        &dns_message(8, 0x0100, "lost.example", 28, 0),
        true,
        2_000,
        1,
    );
    table.expire(6_999);
    assert!(table.take_events().is_empty());
    table.expire(7_000);
    let events = table.take_events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].host.as_deref(), Some("lost.example"));
    assert!(events[0].detail.as_ref().unwrap().get("rcode").is_none());
    assert_eq!(events[0].duration_ms, None);

    table.flush(8_000);
    let flow = table
        .take_events()
        .into_iter()
        .find(|e| e.kind == NetworkEventKind::Flow)
        .unwrap();
    assert_eq!(
        flow.host.as_deref(),
        Some("example.com"),
        "flow row keeps the first qname"
    );
}

#[test]
fn sampled_packets_are_scaled() {
    let mut table = FlowTable::new(GUEST, false);
    table.observe(&out(443), b"", true, 0, 1);
    table.observe(&out(443), b"", true, 1, 4);
    table.flush(2);
    let row = table.take_events().remove(0);
    assert_eq!(detail(&row, "packets"), Some(5));
    assert_eq!(row.bytes_out, 500);
    assert_eq!(detail(&row, "sampled"), Some(4));
}

#[test]
fn tcp_flows_to_a_gateway_listener_are_proxied_unless_dropped() {
    let gateway: IpAddr = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1));
    let mut table = FlowTable::new(GUEST, true).with_listeners(vec![(gateway, 3128)]);
    let to_proxy = packet(Proto::Tcp, GUEST, 40001, gateway, 3128, 100);
    let to_other = packet(Proto::Tcp, GUEST, 40002, gateway, 8080, 100);
    let udp_same_port = packet(Proto::Udp, GUEST, 40003, gateway, 3128, 100);
    table.observe(&to_proxy, b"", true, 1_000, 1);
    table.observe(&to_other, b"", true, 1_000, 1);
    table.observe_denied(&udp_same_port, b"", true, 1_000);
    table.flush(2_000);
    let events = table.take_events();
    let verdict = |port: u16, proto: &str| {
        events
            .iter()
            .find(|e| e.src_port == Some(port) && e.proto.as_deref() == Some(proto))
            .map(|e| e.verdict)
    };
    assert_eq!(verdict(40001, "tcp"), Some(Verdict::Proxied));
    assert_eq!(verdict(40002, "tcp"), Some(Verdict::Allowed));
    assert_eq!(verdict(40003, "udp"), Some(Verdict::Denied));
}

#[test]
fn listener_changes_apply_to_later_buckets() {
    let gateway: IpAddr = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1));
    let mut table = FlowTable::new(GUEST, true).with_listeners(vec![(gateway, 3128)]);
    let tunnel = packet(Proto::Tcp, GUEST, 40004, gateway, 15432, 100);
    table.observe(&tunnel, b"", true, 1_000, 1);
    table.flush(2_000);
    assert_eq!(table.take_events()[0].verdict, Verdict::Allowed);
    table.set_listeners(vec![(gateway, 3128), (gateway, 15432)]);
    table.observe(&tunnel, b"", true, 61_000, 1);
    table.flush(62_000);
    assert_eq!(table.take_events()[0].verdict, Verdict::Proxied);
}

#[test]
fn draining_pending_denied_dns_preserves_its_verdict() {
    for flush in [false, true] {
        let mut table = FlowTable::new(GUEST, true);
        let query = packet(Proto::Udp, GUEST, 5353, REMOTE, 53, 80);
        table.observe_denied(
            &query,
            &dns_message(7, 0x0100, "blocked.example", 1, 0),
            true,
            59_999,
        );
        if flush {
            table.flush(60_000);
        } else {
            table.expire(65_000);
        }
        let dns = table
            .take_events()
            .into_iter()
            .find(|event| event.kind == NetworkEventKind::Dns)
            .unwrap();
        assert_eq!(dns.verdict, Verdict::Denied);
    }
}

#[test]
fn pending_dns_retains_denial_after_its_flow_is_evicted() {
    for flush in [false, true] {
        let mut table = FlowTable::with_capacity(GUEST, true, 1);
        let query = packet(Proto::Udp, GUEST, 5353, REMOTE, 53, 80);
        table.observe_denied(
            &query,
            &dns_message(7, 0x0100, "blocked.example", 1, 0),
            true,
            0,
        );
        table.observe(&out(443), b"", true, 1, 1);
        if flush {
            table.flush(5_000);
        } else {
            table.expire(5_000);
        }
        let dns = table
            .take_events()
            .into_iter()
            .find(|event| event.kind == NetworkEventKind::Dns)
            .unwrap();
        assert_eq!(dns.verdict, Verdict::Denied);
    }
}

#[test]
fn reused_dns_sockets_keep_emitting_transactions_across_bucket_rollover() {
    for proto in [Proto::Udp, Proto::Tcp] {
        let mut table = FlowTable::new(GUEST, true);
        let query = packet(proto, GUEST, 5353, REMOTE, 53, 80);
        let answer = packet(proto, REMOTE, 53, GUEST, 5353, 120);
        for index in 0..8u16 {
            let at = if index < 4 {
                i64::from(index) * 100
            } else {
                MINUTE + i64::from(index) * 100
            };
            let name = format!("query{index}.example.com");
            let framed = |flags| {
                let message = dns_message(index, flags, &name, 1, 0);
                if proto == Proto::Tcp {
                    let mut bytes = (message.len() as u16).to_be_bytes().to_vec();
                    bytes.extend(message);
                    bytes
                } else {
                    message
                }
            };
            table.observe(&query, &framed(0x0100), true, at, 1);
            table.observe(&answer, &framed(0x8180), false, at + 10, 1);
            let events = table.take_events();
            let dns: Vec<_> = events
                .iter()
                .filter(|event| event.kind == NetworkEventKind::Dns)
                .collect();
            assert_eq!(dns.len(), 1, "missing transaction {index} on {proto:?}");
            assert_eq!(dns[0].host.as_deref(), Some(name.as_str()));
            assert_eq!(dns[0].duration_ms, Some(10));
        }
    }
}

#[test]
fn dns_decode_budget_reports_drops_and_resumes_next_second() {
    let mut table = FlowTable::new(GUEST, true);
    let query = packet(Proto::Udp, GUEST, 5353, REMOTE, 53, 80);
    let answer = packet(Proto::Udp, REMOTE, 53, GUEST, 5353, 120);
    for _ in 0..crate::limits::DNS_DECODE_PPS {
        table.observe(&query, b"invalid dns", true, 0, 1);
        assert!(table.take_events().is_empty());
    }
    table.observe(
        &query,
        &dns_message(1, 0x0100, "example.com", 1, 0),
        true,
        1,
        1,
    );
    assert_eq!(table.take_dropped(), 1);
    assert_eq!(table.take_dropped(), 0);
    table.observe(
        &query,
        &dns_message(1, 0x0100, "example.com", 1, 0),
        true,
        1000,
        1,
    );
    table.observe(
        &answer,
        &dns_message(1, 0x8180, "example.com", 1, 1),
        false,
        1010,
        1,
    );
    assert_eq!(
        table
            .take_events()
            .iter()
            .filter(|event| event.kind == NetworkEventKind::Dns)
            .count(),
        1
    );
    assert_eq!(table.take_dropped(), 0);
}
