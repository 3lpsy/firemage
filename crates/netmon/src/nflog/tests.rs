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

#[test]
fn sockets_get_distinct_kernel_assigned_ports_and_do_not_leak_through_exec() {
    use nix::{
        fcntl::{FcntlArg, FdFlag, fcntl},
        sys::socket::{NetlinkAddr, getsockname},
    };
    use std::os::fd::AsRawFd;

    let first = super::socket::open_netlink().unwrap();
    let second = super::socket::open_netlink().unwrap();
    let mut ports = Vec::new();
    for socket in [&first, &second] {
        let address: NetlinkAddr = getsockname(socket.as_raw_fd()).unwrap();
        assert_ne!(address.pid(), 0, "the kernel assigns each socket a port");
        assert_eq!(address.groups(), 0);
        ports.push(address.pid());
        let flags = fcntl(socket.as_raw_fd(), FcntlArg::F_GETFD).unwrap();
        assert!(FdFlag::from_bits_retain(flags).contains(FdFlag::FD_CLOEXEC));
    }
    assert_ne!(ports[0], ports[1]);
}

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
fn inet_ipv6_hooks_use_owned_direction_prefix_and_l3_payload() {
    let guest = "fd70::2".parse().unwrap();
    let gateway = "fd70::1".parse().unwrap();
    for (hook, from_guest) in [(0, true), (1, true), (2, false), (3, false)] {
        let (src, dst) = if from_guest {
            (guest, gateway)
        } else {
            (gateway, guest)
        };
        let frame = crate::testutil::tcp6_frame(src, 40000, dst, 40001, b"data");
        let prefix = if from_guest {
            "fm:inet:out"
        } else {
            "fm:inet:in"
        };
        let nlas = vec![
            PacketNla::PacketHdr(PacketHdr::parse(&[0x86, 0xdd, hook, 0]).unwrap()),
            PacketNla::Prefix(std::ffi::CString::new(prefix).unwrap()),
            PacketNla::Payload(frame[14..].to_vec()),
        ];
        let message = serialize(NetfilterMessage::new(
            NetfilterHeader::new(NetfilterProtoFamily::IPv6, 0, 4096),
            ULogMessage::Packet(nlas),
        ));
        let denied = parse_message(&message).unwrap();
        assert_eq!(denied.len(), 1);
        assert_eq!(denied[0].from_guest, from_guest);
        assert_eq!(
            (denied[0].packet.src, denied[0].packet.dst),
            (src.into(), dst.into())
        );
        assert_eq!(denied[0].packet.payload(&denied[0].data), b"data");
    }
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

fn acknowledgement(sequence: u32, errno: Option<i32>) -> Vec<u8> {
    let mut header = NetlinkHeader::default();
    header.sequence_number = sequence;
    let mut error = netlink_packet_core::ErrorMessage::default();
    error.code = errno.and_then(std::num::NonZeroI32::new);
    let mut message = NetlinkMessage::<NetfilterMessage>::new(header, NetlinkPayload::Error(error));
    message.finalize();
    let mut bytes = vec![0; message.buffer_len()];
    message.serialize(&mut bytes);
    bytes
}

#[test]
fn shutdown_delivers_flushed_packets_until_matching_ack_including_shared_datagram() {
    let frame = tcp_frame(GUEST, 40000, REMOTE, 53, b"dns");
    let packet = packet_message(0, &frame[14..], vec![]);
    let mut last = acknowledgement(17, None);
    last.extend_from_slice(&packet);
    let mut replies =
        std::collections::VecDeque::from([packet.clone(), acknowledgement(16, None), last]);
    let mut delivered = Vec::new();
    let drops = super::ack::receive(
        17,
        |buffer| {
            let reply = replies.pop_front().expect("matching ACK ends receive");
            buffer[..reply.len()].copy_from_slice(&reply);
            Ok(reply.len())
        },
        |bytes| delivered.extend(parse_message(bytes).unwrap()),
    )
    .unwrap();
    assert_eq!(drops, 0);
    assert!(replies.is_empty());
    assert_eq!(delivered.len(), 2);
    assert!(
        delivered
            .iter()
            .all(|packet| packet.packet.dst_port == Some(53))
    );
}

#[test]
fn shutdown_counts_netlink_overflow_and_reports_kernel_error_or_missing_ack() {
    let ack = acknowledgement(1, None);
    let mut calls = 0;
    assert_eq!(
        super::ack::receive(
            1,
            |buffer| {
                calls += 1;
                if calls == 1 {
                    return Err(std::io::Error::from_raw_os_error(libc::ENOBUFS));
                }
                buffer[..ack.len()].copy_from_slice(&ack);
                Ok(ack.len())
            },
            |_| {}
        )
        .unwrap(),
        1
    );
    let ack = acknowledgement(1, Some(-libc::EPERM));
    let error = super::ack::receive(
        1,
        |buffer| {
            buffer[..ack.len()].copy_from_slice(&ack);
            Ok(ack.len())
        },
        |_| {},
    )
    .unwrap_err();
    assert_eq!(error.raw_os_error(), Some(libc::EPERM));
    let ack = acknowledgement(2, None);
    let mut calls = 0;
    let error = super::ack::receive(
        1,
        |buffer| {
            calls += 1;
            buffer[..ack.len()].copy_from_slice(&ack);
            Ok(ack.len())
        },
        |_| {},
    )
    .unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);
    assert_eq!(
        calls, 256,
        "busy traffic cannot extend shutdown indefinitely"
    );
}
