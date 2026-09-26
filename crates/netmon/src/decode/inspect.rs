//! Chooses the decoder for a packet by protocol, ports and the first payload bytes.
use super::{
    ClientHello, DnsMessage, HttpRequest, dns::parse_dns, http::parse_request,
    tls::parse_client_hello,
};
use crate::packet::Proto;

const DNS_PORT: u16 = 53;
const QUIC_PORT: u16 = 443;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decoded {
    Tls(ClientHello),
    Http(HttpRequest),
    Dns(DnsMessage),
    Quic,
}

/// `payload` is the transport payload; ports are the guest and remote side of the flow.
pub fn inspect(
    proto: Proto,
    guest_port: Option<u16>,
    remote_port: Option<u16>,
    payload: &[u8],
) -> Option<Decoded> {
    let is_dns = guest_port == Some(DNS_PORT) || remote_port == Some(DNS_PORT);
    match proto {
        Proto::Tcp => {
            if is_dns && let Some(message) = payload.get(2..).and_then(parse_dns) {
                return Some(Decoded::Dns(message));
            }
            match payload.first()? {
                0x16 => parse_client_hello(payload).map(Decoded::Tls),
                b if b.is_ascii_uppercase() => parse_request(payload).map(Decoded::Http),
                _ => None,
            }
        }
        Proto::Udp if is_dns => parse_dns(payload).map(Decoded::Dns),
        Proto::Udp if remote_port == Some(QUIC_PORT) => Some(Decoded::Quic),
        _ => None,
    }
}
