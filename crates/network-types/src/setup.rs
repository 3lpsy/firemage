use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::net::{IpAddr, Ipv4Addr};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NetworkSetup {
    pub interface: String,
    pub gateway_mac: String,
    pub addresses: Vec<SetupAddress>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetupAddress {
    pub guest: IpAddr,
    pub gateway: IpAddr,
    pub prefix: u8,
}
impl NetworkSetup {
    pub fn ensure_valid(&self) -> Result<crate::NetworkIdentity> {
        firemage_errors::ensure_valid!(
            self.interface == "eth0",
            "managed network interface must be eth0"
        );
        ensure_mac(&self.gateway_mac)?;
        let mut pairs = Vec::new();
        for address in &self.addresses {
            firemage_errors::ensure_valid!(
                (address.guest.is_ipv4() && (1..=30).contains(&address.prefix))
                    || (address.guest.is_ipv6() && address.prefix == 128),
                "invalid guest network prefix"
            );
            if let (IpAddr::V4(guest), IpAddr::V4(gateway)) = (address.guest, address.gateway) {
                let mask = u32::MAX << (32 - address.prefix);
                let network = u32::from(guest) & mask;
                let broadcast = network | !mask;
                firemage_errors::ensure_valid!(
                    is_usable_ipv4(guest)
                        && is_usable_ipv4(gateway)
                        && u32::from(gateway) & mask == network
                        && [guest, gateway].into_iter().all(|ip| {
                            let value = u32::from(ip);
                            value != network && value != broadcast
                        }),
                    "guest and gateway must be usable IPv4 addresses in the configured subnet"
                );
            }
            pairs.push(crate::GuestGateway::new(address.guest, address.gateway)?);
        }
        crate::NetworkIdentity::new(pairs)
    }
}

fn is_usable_ipv4(address: Ipv4Addr) -> bool {
    !address.is_unspecified()
        && !address.is_loopback()
        && !address.is_link_local()
        && !address.is_multicast()
        && address != Ipv4Addr::BROADCAST
}
pub fn ensure_mac(value: &str) -> Result<[u8; 6]> {
    let parts: Vec<_> = value.split(':').collect();
    firemage_errors::ensure_valid!(
        parts.len() == 6 && parts.iter().all(|p| p.len() == 2),
        "invalid MAC address"
    );
    let mut bytes = [0; 6];
    for (byte, part) in bytes.iter_mut().zip(parts) {
        *byte = u8::from_str_radix(part, 16)?;
    }
    firemage_errors::ensure_valid!(
        bytes[0] & 1 == 0 && bytes != [0; 6],
        "invalid unicast MAC address"
    );
    Ok(bytes)
}

#[cfg(test)]
mod tests;
