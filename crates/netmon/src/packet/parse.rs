//! Five-tuple extraction with etherparse; tolerant of truncated frames.
use etherparse::{EtherType, IpNumber, LaxNetSlice, LaxSlicedPacket, TransportSlice};
use std::net::IpAddr;

/// Ethernet header length; nflog ingress payloads start after it.
pub const ETHERNET_HEADER_LEN: usize = 14;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Proto {
    Tcp,
    Udp,
    Icmp,
    Arp,
    /// Any other IP protocol number.
    Other(u16),
}

impl Proto {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Tcp => "tcp",
            Self::Udp => "udp",
            Self::Icmp => "icmp",
            Self::Arp => "arp",
            Self::Other(_) => "other",
        }
    }

    fn from_ip_number(number: IpNumber) -> Self {
        match number {
            IpNumber::TCP => Self::Tcp,
            IpNumber::UDP => Self::Udp,
            IpNumber::ICMP | IpNumber::IPV6_ICMP => Self::Icmp,
            other => Self::Other(u16::from(other.0)),
        }
    }
}

/// Parsed addressing of one frame; `payload_offset` indexes the transport payload in the parsed bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Packet {
    pub proto: Proto,
    pub src: IpAddr,
    pub src_port: Option<u16>,
    pub dst: IpAddr,
    pub dst_port: Option<u16>,
    pub wire_len: u32,
    pub payload_offset: usize,
}

impl Packet {
    /// The transport payload within the bytes this packet was parsed from.
    pub fn payload<'a>(&self, bytes: &'a [u8]) -> &'a [u8] {
        bytes.get(self.payload_offset..).unwrap_or(&[])
    }
}

/// Parses a frame starting at the Ethernet header.
pub fn parse_ethernet(frame: &[u8], wire_len: u32) -> Option<Packet> {
    let sliced = LaxSlicedPacket::from_ethernet(frame).ok()?;
    from_sliced(frame, &sliced, wire_len)
}

/// Parses bytes starting at the L3 header identified by `ethertype`.
pub fn parse_l3(bytes: &[u8], ethertype: u16, wire_len: u32) -> Option<Packet> {
    let sliced = LaxSlicedPacket::from_ether_type(EtherType(ethertype), bytes);
    from_sliced(bytes, &sliced, wire_len)
}

fn from_sliced(base: &[u8], sliced: &LaxSlicedPacket, wire_len: u32) -> Option<Packet> {
    let offset = |slice: &[u8]| slice.as_ptr() as usize - base.as_ptr() as usize;
    let (src, dst, ip_number, ip_payload) = match sliced.net.as_ref()? {
        LaxNetSlice::Ipv4(ip) => {
            let header = ip.header();
            let payload = ip.payload();
            (
                IpAddr::V4(header.source_addr()),
                IpAddr::V4(header.destination_addr()),
                payload.ip_number,
                payload.payload,
            )
        }
        LaxNetSlice::Ipv6(ip) => {
            let header = ip.header();
            let payload = ip.payload();
            (
                IpAddr::V6(header.source_addr()),
                IpAddr::V6(header.destination_addr()),
                payload.ip_number,
                payload.payload,
            )
        }
        LaxNetSlice::Arp(arp) => {
            let arp = arp.to_packet().try_eth_ipv4().ok()?;
            return Some(Packet {
                proto: Proto::Arp,
                src: IpAddr::V4(arp.sender_ipv4.into()),
                src_port: None,
                dst: IpAddr::V4(arp.target_ipv4.into()),
                dst_port: None,
                wire_len,
                payload_offset: base.len(),
            });
        }
    };
    let proto = Proto::from_ip_number(ip_number);
    let (src_port, dst_port, payload_offset) = match (proto, sliced.transport.as_ref()) {
        (Proto::Tcp, Some(TransportSlice::Tcp(tcp))) => (
            Some(tcp.source_port()),
            Some(tcp.destination_port()),
            offset(tcp.payload()),
        ),
        (Proto::Udp, Some(TransportSlice::Udp(udp))) => (
            Some(udp.source_port()),
            Some(udp.destination_port()),
            offset(udp.payload()),
        ),
        // Truncated or fragmented transport header: no ports to key on.
        (Proto::Tcp | Proto::Udp, _) => (None, None, base.len()),
        _ => (None, None, offset(ip_payload)),
    };
    Some(Packet {
        proto,
        src,
        src_port,
        dst,
        dst_port,
        wire_len,
        payload_offset,
    })
}

/// Frame length implied by the IP header at `l3`, plus the Ethernet header.
pub(crate) fn wire_len_from_l3(l3: &[u8]) -> Option<u32> {
    let total = match l3.first()? >> 4 {
        4 => u32::from(u16::from_be_bytes([*l3.get(2)?, *l3.get(3)?])),
        6 => 40 + u32::from(u16::from_be_bytes([*l3.get(4)?, *l3.get(5)?])),
        _ => return None,
    };
    Some(total + ETHERNET_HEADER_LEN as u32)
}
