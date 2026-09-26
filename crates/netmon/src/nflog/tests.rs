use super::parse_message;
use crate::{packet::Proto, testutil::tcp_frame};
use netlink_packet_core::{NetlinkHeader, NetlinkMessage, NetlinkPayload};
use netlink_packet_netfilter::{
    NetfilterHeader, NetfilterMessage, NetfilterProtoFamily,
    nflog::{ConfigCmd, ConfigNla, PacketHdr, PacketNla, TimeStamp, ULogMessage},
};
use std::net::{IpAddr, Ipv4Addr};

const GUEST: Ipv4Addr = Ipv4Addr::new(10, 0, 0, 2);
const REMOTE: Ipv4Addr = Ipv4Addr::new(1, 1, 1, 1);

fn packet_message(hook: u8, payload: &[u8], extra: Vec<PacketNla>) -> Vec<u8> {
    let hdr = PacketHdr::parse(&[0x08, 0x00, hook, 0]).unwrap();
    let mut nlas = vec![PacketNla::PacketHdr(hdr), PacketNla::IfIndexInDev(3)];
    nlas.extend(extra);
    nlas.push(PacketNla::Payload(payload.to_vec()));
    serialize(NetfilterMessage::new(
        NetfilterHeader::new(NetfilterProtoFamily::NetDev, 0, 4096),
        ULogMessage::Packet(nlas),
    ))
}

fn serialize(message: NetfilterMessage) -> Vec<u8> {
    let mut message = NetlinkMessage::new(NetlinkHeader::default(), NetlinkPayload::from(message));
    message.finalize();
    let mut buf = vec![0u8; message.buffer_len()];
    message.serialize(&mut buf);
    buf
}

fn timestamp(sec: u64, usec: u64) -> PacketNla {
    let mut raw = sec.to_be_bytes().to_vec();
    raw.extend(usec.to_be_bytes());
    PacketNla::Timestamp(TimeStamp::parse(&raw).unwrap())
}

#[test]
fn ingress_payload_starts_at_l3() {
    let frame = tcp_frame(GUEST, 40000, REMOTE, 25, b"EHLO");
    let bytes = packet_message(0, &frame[14..], vec![timestamp(1_700_000_000, 250_000)]);
    let denied = parse_message(&bytes).expect("parses");
    assert_eq!(denied.len(), 1);
    let item = &denied[0];
    assert!(item.from_guest);
    assert_eq!(item.packet.proto, Proto::Tcp);
    assert_eq!(
        (item.packet.src, item.packet.dst_port),
        (IpAddr::V4(GUEST), Some(25))
    );
    assert_eq!(item.wire_len, frame.len() as u32);
    assert_eq!(item.packet.payload(&item.data), b"EHLO");
    assert_eq!(item.at, Some(1_700_000_000_250));
}

#[test]
fn egress_payload_starts_at_ethernet() {
    let frame = tcp_frame(REMOTE, 25, GUEST, 40000, b"220");
    let bytes = packet_message(1, &frame, vec![]);
    let denied = parse_message(&bytes).expect("parses");
    let item = &denied[0];
    assert!(!item.from_guest);
    assert_eq!(
        (item.packet.src, item.packet.dst),
        (IpAddr::V4(REMOTE), IpAddr::V4(GUEST))
    );
    assert_eq!(item.wire_len, frame.len() as u32);
    assert_eq!(item.packet.payload(&item.data), b"220");
    assert_eq!(item.at, None);
}

#[test]
fn truncated_copy_keeps_the_ip_length() {
    let frame = tcp_frame(GUEST, 1, REMOTE, 2, &[0u8; 400]);
    let bytes = packet_message(0, &frame[14..14 + 128], vec![]);
    let denied = parse_message(&bytes).unwrap();
    assert_eq!(denied[0].wire_len, frame.len() as u32);
    assert_eq!(denied[0].data.len(), 128);
}

#[test]
fn batched_datagram_skips_config_and_unparseable_packets() {
    let frame = tcp_frame(GUEST, 1, REMOTE, 2, b"");
    let mut bytes = packet_message(0, &frame[14..], vec![]);
    bytes.extend(serialize(NetfilterMessage::new(
        NetfilterHeader::new(NetfilterProtoFamily::Unspec, 0, 4096),
        ULogMessage::Config(vec![ConfigNla::Cmd(ConfigCmd::Bind)]),
    )));
    bytes.extend(packet_message(0, &[0xff; 3], vec![]));
    bytes.extend(packet_message(1, &frame, vec![]));
    let denied = parse_message(&bytes).unwrap();
    assert_eq!(denied.len(), 2);
    assert!(denied[0].from_guest && !denied[1].from_guest);
    assert!(parse_message(&[1, 2, 3]).unwrap().is_empty());
    let mut bad_len = packet_message(0, &frame[14..], vec![]);
    bad_len[0..4].copy_from_slice(&8u32.to_le_bytes());
    assert!(parse_message(&bad_len).is_err());
}
