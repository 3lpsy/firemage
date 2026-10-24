//! Pure decoding of nflog packet messages into denied packets.
use crate::packet::{ETHERNET_HEADER_LEN, Packet, parse_ethernet, parse_l3, wire_len_from_l3};
use anyhow::{Context, bail};
use netlink_packet_core::{NetlinkMessage, NetlinkPayload, Nla};
use netlink_packet_netfilter::{
    NetfilterMessage, NetfilterMessageInner,
    nflog::{PacketNla, ULogMessage},
};

/// Netfilter netdev hooks as carried in `PacketHdr.hook`.
const HOOK_INGRESS: u8 = 0;
const HOOK_EGRESS: u8 = 1;
const NETLINK_HEADER_LEN: usize = 16;

/// One dropped packet; `packet.payload_offset` indexes into `data`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeniedPacket {
    /// Ingress hook (guest -> host); egress otherwise.
    pub from_guest: bool,
    pub wire_len: u32,
    pub packet: Packet,
    /// The logged bytes: L3 onwards for ingress, Ethernet onwards for egress.
    pub data: Vec<u8>,
    /// Kernel timestamp in ms when the message carried one.
    pub at: Option<i64>,
}

/// Decodes every packet message in one netlink datagram; unparseable packets are skipped.
pub fn parse_message(bytes: &[u8]) -> anyhow::Result<Vec<DeniedPacket>> {
    let mut out = Vec::new();
    let mut offset = 0;
    while bytes.len().saturating_sub(offset) >= NETLINK_HEADER_LEN {
        let message = NetlinkMessage::<NetfilterMessage>::deserialize(&bytes[offset..])
            .context("netlink message")?;
        let len = message.header.length as usize;
        if len < NETLINK_HEADER_LEN {
            bail!("netlink length {len} too short");
        }
        if let NetlinkPayload::InnerMessage(NetfilterMessage {
            inner: NetfilterMessageInner::ULog(ULogMessage::Packet(nlas)),
            ..
        }) = message.payload
        {
            out.extend(denied_from_nlas(nlas));
        }
        offset += (len + 3) & !3;
    }
    Ok(out)
}

fn denied_from_nlas(nlas: Vec<PacketNla>) -> Option<DeniedPacket> {
    let mut hw_protocol = 0u16;
    let mut hook = HOOK_INGRESS;
    let mut data = None;
    let mut at = None;
    let mut capture = None;
    for nla in nlas {
        match nla {
            PacketNla::PacketHdr(hdr) => {
                // The crate keeps the fields private; the wire layout is hw_protocol(be16), hook, pad.
                let mut raw = [0u8; 4];
                hdr.emit_value(&mut raw);
                hw_protocol = u16::from_be_bytes([raw[0], raw[1]]);
                hook = raw[2];
            }
            PacketNla::Timestamp(ts) => {
                let mut raw = [0u8; 16];
                ts.emit_value(&mut raw);
                let sec = u64::from_be_bytes(raw[..8].try_into().ok()?);
                let usec = u64::from_be_bytes(raw[8..].try_into().ok()?);
                at = Some((sec * 1000 + usec / 1000) as i64);
            }
            PacketNla::Prefix(prefix) => {
                capture = match prefix.to_str().unwrap_or("") {
                    "fm:inet:out" => Some(true),
                    "fm:inet:in" => Some(false),
                    _ => None,
                }
            }
            PacketNla::Payload(payload) => data = Some(payload),
            _ => {}
        }
    }
    let data = data?;
    // Egress logs start at the Ethernet header; ingress logs have it pulled already.
    let (packet, from_guest) = if capture.is_none() && hook == HOOK_EGRESS {
        let wire_len = data
            .get(ETHERNET_HEADER_LEN..)
            .and_then(wire_len_from_l3)
            .unwrap_or(data.len() as u32);
        (parse_ethernet(&data, wire_len)?, false)
    } else {
        let wire_len = wire_len_from_l3(&data).unwrap_or((data.len() + ETHERNET_HEADER_LEN) as u32);
        (
            parse_l3(&data, hw_protocol, wire_len)?,
            capture.unwrap_or(true),
        )
    };
    Some(DeniedPacket {
        from_guest,
        wire_len: packet.wire_len,
        packet,
        data,
        at,
    })
}
