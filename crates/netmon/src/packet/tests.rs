use super::{Proto, parse_ethernet, parse_l3, wire_len_from_l3};
use crate::testutil::{arp_frame, icmp_frame, tcp_frame, tcp6_frame, udp_frame};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

const GUEST: Ipv4Addr = Ipv4Addr::new(10, 0, 0, 2);
const REMOTE: Ipv4Addr = Ipv4Addr::new(93, 184, 216, 34);

#[test]
fn ipv4_tcp_five_tuple_and_payload() {
    let frame = tcp_frame(GUEST, 40000, REMOTE, 443, b"hello");
    let packet = parse_ethernet(&frame, 1500).expect("parses");
    assert_eq!(packet.proto, Proto::Tcp);
    assert_eq!(
        (packet.src, packet.src_port),
        (IpAddr::V4(GUEST), Some(40000))
    );
    assert_eq!(
        (packet.dst, packet.dst_port),
        (IpAddr::V4(REMOTE), Some(443))
    );
    assert_eq!(packet.wire_len, 1500);
    assert_eq!(packet.payload(&frame), b"hello");
}

#[test]
fn ipv4_udp_and_icmp_and_ipv6() {
    let frame = udp_frame(GUEST, 5353, REMOTE, 53, b"q");
    let packet = parse_ethernet(&frame, frame.len() as u32).unwrap();
    assert_eq!(packet.proto, Proto::Udp);
    assert_eq!(packet.dst_port, Some(53));
    assert_eq!(packet.payload(&frame), b"q");

    let frame = icmp_frame(GUEST, REMOTE);
    let packet = parse_ethernet(&frame, frame.len() as u32).unwrap();
    assert_eq!(packet.proto, Proto::Icmp);
    assert_eq!((packet.src_port, packet.dst_port), (None, None));

    let src = Ipv6Addr::new(0xfd00, 0, 0, 0, 0, 0, 0, 2);
    let dst = Ipv6Addr::new(0x2606, 0x4700, 0, 0, 0, 0, 0, 0x1111);
    let frame = tcp6_frame(src, 5000, dst, 443, b"x");
    let packet = parse_ethernet(&frame, frame.len() as u32).unwrap();
    assert_eq!(packet.proto, Proto::Tcp);
    assert_eq!((packet.src, packet.dst), (IpAddr::V6(src), IpAddr::V6(dst)));
    assert_eq!(packet.dst_port, Some(443));
    assert_eq!(packet.payload(&frame), b"x");
}

#[test]
fn arp_uses_sender_and_target_addresses() {
    let frame = arp_frame(GUEST, Ipv4Addr::new(10, 0, 0, 1));
    let packet = parse_ethernet(&frame, frame.len() as u32).unwrap();
    assert_eq!(packet.proto, Proto::Arp);
    assert_eq!(packet.src, IpAddr::V4(GUEST));
    assert_eq!(packet.dst, IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1)));
    assert!(packet.payload(&frame).is_empty());
}

#[test]
fn truncated_frames_never_panic() {
    let frame = tcp_frame(GUEST, 40000, REMOTE, 443, b"payload-bytes");
    for len in 0..frame.len() {
        let parsed = parse_ethernet(&frame[..len], frame.len() as u32);
        // Partial transport captures retain L3 identity without inventing ports.
        if len < 14 + 20 {
            assert!(parsed.is_none(), "len {len}");
        } else if len < 14 + 20 + 20 {
            let packet = parsed.expect("IP header present");
            assert_eq!((packet.src_port, packet.dst_port), (None, None));
            assert!(packet.payload(&frame[..len]).is_empty());
        } else {
            let packet = parsed.expect("headers present");
            assert_eq!(packet.dst_port, Some(443));
            assert!(packet.payload(&frame[..len]).len() <= len - 54);
        }
    }
}

#[test]
fn l3_parse_matches_ethernet_parse_and_rejects_unknown_ethertype() {
    let frame = tcp_frame(GUEST, 40000, REMOTE, 80, b"GET");
    let from_eth = parse_ethernet(&frame, 100).unwrap();
    let from_l3 = parse_l3(&frame[14..], 0x0800, 100).unwrap();
    assert_eq!(
        (from_l3.src, from_l3.dst, from_l3.dst_port),
        (from_eth.src, from_eth.dst, from_eth.dst_port)
    );
    assert_eq!(from_l3.payload(&frame[14..]), b"GET");
    assert!(parse_l3(&frame[14..], 0x88cc, 100).is_none());
    let mut lldp = frame.clone();
    lldp[12..14].copy_from_slice(&0x88ccu16.to_be_bytes());
    assert!(parse_ethernet(&lldp, 100).is_none());
}

#[test]
fn wire_len_from_ip_headers() {
    let frame = tcp_frame(GUEST, 1, REMOTE, 2, &[0u8; 100]);
    assert_eq!(wire_len_from_l3(&frame[14..]), Some(frame.len() as u32));
    let frame6 = tcp6_frame(Ipv6Addr::LOCALHOST, 1, Ipv6Addr::LOCALHOST, 2, &[0u8; 10]);
    assert_eq!(wire_len_from_l3(&frame6[14..]), Some(frame6.len() as u32));
    assert_eq!(wire_len_from_l3(&[0x10]), None);
}
