//! Frame builders shared by the unit tests.
use etherparse::PacketBuilder;
use std::net::{Ipv4Addr, Ipv6Addr};

const MAC_A: [u8; 6] = [2, 0, 0, 0, 0, 1];
const MAC_B: [u8; 6] = [2, 0, 0, 0, 0, 2];

pub fn tcp_frame(src: Ipv4Addr, sport: u16, dst: Ipv4Addr, dport: u16, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    PacketBuilder::ethernet2(MAC_A, MAC_B)
        .ipv4(src.octets(), dst.octets(), 64)
        .tcp(sport, dport, 1, 1024)
        .write(&mut out, payload)
        .expect("tcp frame");
    out
}

pub fn udp_frame(src: Ipv4Addr, sport: u16, dst: Ipv4Addr, dport: u16, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    PacketBuilder::ethernet2(MAC_A, MAC_B)
        .ipv4(src.octets(), dst.octets(), 64)
        .udp(sport, dport)
        .write(&mut out, payload)
        .expect("udp frame");
    out
}

pub fn tcp6_frame(src: Ipv6Addr, sport: u16, dst: Ipv6Addr, dport: u16, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    PacketBuilder::ethernet2(MAC_A, MAC_B)
        .ipv6(src.octets(), dst.octets(), 64)
        .tcp(sport, dport, 1, 1024)
        .write(&mut out, payload)
        .expect("tcp6 frame");
    out
}

pub fn icmp_frame(src: Ipv4Addr, dst: Ipv4Addr) -> Vec<u8> {
    let mut out = Vec::new();
    PacketBuilder::ethernet2(MAC_A, MAC_B)
        .ipv4(src.octets(), dst.octets(), 64)
        .icmpv4_echo_request(7, 1)
        .write(&mut out, b"ping")
        .expect("icmp frame");
    out
}

/// An ARP request for `target` from `sender`.
pub fn arp_frame(sender: Ipv4Addr, target: Ipv4Addr) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend(MAC_B);
    out.extend(MAC_A);
    out.extend(0x0806u16.to_be_bytes());
    out.extend(1u16.to_be_bytes());
    out.extend(0x0800u16.to_be_bytes());
    out.extend([6, 4]);
    out.extend(1u16.to_be_bytes());
    out.extend(MAC_A);
    out.extend(sender.octets());
    out.extend([0u8; 6]);
    out.extend(target.octets());
    out
}

/// A TLS 1.2-style ClientHello record with optional SNI and ALPN.
pub fn client_hello(sni: Option<&str>, alpn: &[&str]) -> Vec<u8> {
    let mut ext = Vec::new();
    if let Some(name) = sni {
        let mut list = vec![0u8];
        list.extend((name.len() as u16).to_be_bytes());
        list.extend(name.as_bytes());
        let mut data = (list.len() as u16).to_be_bytes().to_vec();
        data.extend(list);
        push_extension(&mut ext, 0, &data);
    }
    if !alpn.is_empty() {
        let mut list = Vec::new();
        for id in alpn {
            list.push(id.len() as u8);
            list.extend(id.as_bytes());
        }
        let mut data = (list.len() as u16).to_be_bytes().to_vec();
        data.extend(list);
        push_extension(&mut ext, 16, &data);
    }
    push_extension(&mut ext, 43, &[2, 3, 4]);
    let mut body = vec![3u8, 3];
    body.extend([0x11u8; 32]);
    body.push(0);
    body.extend(4u16.to_be_bytes());
    body.extend([0x13, 0x01, 0x13, 0x02]);
    body.extend([1, 0]);
    body.extend((ext.len() as u16).to_be_bytes());
    body.extend(ext);
    let mut handshake = vec![1u8];
    handshake.extend(&(body.len() as u32).to_be_bytes()[1..]);
    handshake.extend(body);
    let mut record = vec![0x16, 3, 1];
    record.extend((handshake.len() as u16).to_be_bytes());
    record.extend(handshake);
    record
}

fn push_extension(out: &mut Vec<u8>, kind: u16, data: &[u8]) {
    out.extend(kind.to_be_bytes());
    out.extend((data.len() as u16).to_be_bytes());
    out.extend(data);
}

/// A DNS message with one question; `flags` 0x0100 is a query, 0x8180 a response.
pub fn dns_message(id: u16, flags: u16, name: &str, qtype: u16, answers: u16) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend(id.to_be_bytes());
    out.extend(flags.to_be_bytes());
    out.extend(1u16.to_be_bytes());
    out.extend(answers.to_be_bytes());
    out.extend([0u8; 4]);
    for label in name.split('.') {
        out.push(label.len() as u8);
        out.extend(label.as_bytes());
    }
    out.push(0);
    out.extend(qtype.to_be_bytes());
    out.extend(1u16.to_be_bytes());
    out
}
