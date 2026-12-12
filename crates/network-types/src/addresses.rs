use anyhow::Result;
use ipnet::IpNet;
use std::net::{IpAddr, Ipv6Addr};

/// Numeric endpoints compare by address, including IPv4-mapped IPv6 spellings.
pub fn canonical_host(host: &str) -> String {
    host.parse::<IpAddr>()
        .map(|address| address.to_canonical().to_string())
        .unwrap_or_else(|_| host.to_ascii_lowercase())
}

pub fn canonical_net(net: IpNet) -> Result<IpNet> {
    if let IpNet::V6(net) = net
        && let Some(address) = net.addr().to_ipv4_mapped()
    {
        firemage_errors::ensure_valid!(
            net.prefix_len() >= 96,
            "mapped IPv4 CIDRs require prefix 96 or longer"
        );
        return Ok(IpNet::new(address.into(), net.prefix_len() - 96)?.trunc());
    }
    Ok(net.trunc())
}

/// Managed IPv6 identities use native global or unique-local unicast addresses.
pub fn is_managed_ipv6(address: Ipv6Addr) -> bool {
    let segments = address.segments();
    let global = segments[0] & 0xe000 == 0x2000;
    let unique_local = segments[0] & 0xfe00 == 0xfc00;
    (global || unique_local)
        && segments[0] != 0x2002
        && !(segments[0] == 0x2001 && segments[1] == 0)
}

pub fn ensure_native_ipv6(address: Ipv6Addr) -> Result<()> {
    firemage_errors::ensure_valid!(
        is_managed_ipv6(address),
        "IPv6 identity must be native global or unique-local unicast"
    );
    Ok(())
}
