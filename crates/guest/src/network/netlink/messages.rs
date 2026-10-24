use super::codec::attribute;
use firemage_network_types::SetupAddress;
use std::net::IpAddr;

pub(super) fn family(address: IpAddr) -> u8 {
    if address.is_ipv4() {
        libc::AF_INET as u8
    } else {
        libc::AF_INET6 as u8
    }
}

pub(super) fn ip_bytes(address: IpAddr) -> Vec<u8> {
    match address {
        IpAddr::V4(ip) => ip.octets().to_vec(),
        IpAddr::V6(ip) => ip.octets().to_vec(),
    }
}

pub(in crate::network) fn link(index: u32, up: bool) -> Vec<u8> {
    let mut message = vec![0; 16];
    message[4..8].copy_from_slice(&index.to_ne_bytes());
    message[8..12].copy_from_slice(&(if up { libc::IFF_UP as u32 } else { 0 }).to_ne_bytes());
    message[12..16].copy_from_slice(&(libc::IFF_UP as u32).to_ne_bytes());
    message
}

pub(in crate::network) fn address(index: u32, address: &SetupAddress) -> Vec<u8> {
    let flags = 0x80 | if address.guest.is_ipv6() { 0x02 } else { 0 };
    let mut message = vec![family(address.guest), address.prefix, flags, 0];
    message.extend_from_slice(&index.to_ne_bytes());
    let bytes = ip_bytes(address.guest);
    attribute(&mut message, 1, &bytes); // IFA_ADDRESS
    if address.guest.is_ipv4() {
        attribute(&mut message, 2, &bytes); // IFA_LOCAL
    }
    message
}

fn route(index: u32, address: &SetupAddress, prefix: u8, scope: u8) -> Vec<u8> {
    let mut message = vec![
        family(address.guest),
        prefix,
        0,
        0,
        254,
        4,
        scope,
        1,
        0,
        0,
        0,
        0,
    ];
    attribute(&mut message, 4, &index.to_ne_bytes()); // RTA_OIF
    attribute(&mut message, 7, &ip_bytes(address.guest)); // RTA_PREFSRC
    message
}

pub(in crate::network) fn gateway_route(index: u32, address: &SetupAddress) -> Vec<u8> {
    let prefix = if address.gateway.is_ipv6() { 128 } else { 32 };
    let mut message = route(index, address, prefix, 253);
    attribute(&mut message, 1, &ip_bytes(address.gateway)); // RTA_DST
    message
}

// IPv4 allocation pools are routed through the gateway, including host targets in that pool.
pub(in crate::network) fn allocation_route(index: u32, address: &SetupAddress) -> Option<Vec<u8>> {
    let IpAddr::V4(guest) = address.guest else {
        return None;
    };
    let mask = if address.prefix == 0 {
        0
    } else {
        u32::MAX << (32 - address.prefix)
    };
    let network = std::net::Ipv4Addr::from(u32::from(guest) & mask);
    let mut message = route(index, address, address.prefix, 0);
    attribute(&mut message, 1, &network.octets()); // RTA_DST
    attribute(&mut message, 5, &ip_bytes(address.gateway)); // RTA_GATEWAY
    Some(message)
}

pub(in crate::network) fn default_route(index: u32, address: &SetupAddress) -> Vec<u8> {
    let mut message = route(index, address, 0, 0);
    attribute(&mut message, 5, &ip_bytes(address.gateway)); // RTA_GATEWAY
    message
}

pub(in crate::network) fn neighbor(index: u32, gateway: IpAddr, mac: &[u8; 6]) -> Vec<u8> {
    let mut message = vec![family(gateway), 0, 0, 0];
    message.extend_from_slice(&index.to_ne_bytes());
    message.extend_from_slice(&0x80u16.to_ne_bytes()); // NUD_PERMANENT
    message.extend_from_slice(&[if gateway.is_ipv6() { 0x80 } else { 0 }, 1]);
    attribute(&mut message, 1, &ip_bytes(gateway)); // NDA_DST
    attribute(&mut message, 2, mac); // NDA_LLADDR
    message
}
