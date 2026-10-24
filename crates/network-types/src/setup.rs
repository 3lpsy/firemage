use anyhow::{Result, ensure};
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
        ensure!(
            self.interface == "eth0",
            "managed network interface must be eth0"
        );
        ensure_mac(&self.gateway_mac)?;
        let mut pairs = Vec::new();
        for address in &self.addresses {
            ensure!(
                (address.guest.is_ipv4() && (1..=30).contains(&address.prefix))
                    || (address.guest.is_ipv6() && address.prefix == 128),
                "invalid guest network prefix"
            );
            if let (IpAddr::V4(guest), IpAddr::V4(gateway)) = (address.guest, address.gateway) {
                let mask = u32::MAX << (32 - address.prefix);
                let network = u32::from(guest) & mask;
                let broadcast = network | !mask;
                ensure!(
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
    ensure!(
        parts.len() == 6 && parts.iter().all(|p| p.len() == 2),
        "invalid MAC address"
    );
    let mut bytes = [0; 6];
    for (byte, part) in bytes.iter_mut().zip(parts) {
        *byte = u8::from_str_radix(part, 16)?;
    }
    ensure!(
        bytes[0] & 1 == 0 && bytes != [0; 6],
        "invalid unicast MAC address"
    );
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup(guest: &str, gateway: &str, prefix: u8) -> NetworkSetup {
        NetworkSetup {
            interface: "eth0".into(),
            gateway_mac: "02:01:02:03:04:05".into(),
            addresses: vec![SetupAddress {
                guest: guest.parse().unwrap(),
                gateway: gateway.parse().unwrap(),
                prefix,
            }],
        }
    }

    #[test]
    fn setup_rejects_invalid_subnets_and_family_pairs() {
        for (guest, gateway, prefix) in [
            ("10.0.0.2", "10.0.1.1", 24),
            ("10.0.0.0", "10.0.0.1", 24),
            ("10.0.0.2", "10.0.0.255", 24),
            ("127.0.0.2", "127.0.0.1", 24),
            ("169.254.0.2", "169.254.0.1", 24),
            ("10.0.0.2", "fd70::1", 24),
            ("fd70::2", "fd70::1", 64),
            ("::ffff:10.0.0.2", "::ffff:10.0.0.1", 128),
        ] {
            assert!(
                setup(guest, gateway, prefix).ensure_valid().is_err(),
                "{guest}/{prefix} via {gateway}"
            );
        }
        assert!(setup("10.0.0.2", "10.0.0.1", 24).ensure_valid().is_ok());
        assert!(setup("fd70::2", "fd70::1", 128).ensure_valid().is_ok());
    }

    #[test]
    fn setup_rejects_non_eth0_duplicate_family_and_nonunicast_mac() {
        let mut config = setup("fd70::2", "fd70::1", 128);
        config.interface = "lo".into();
        assert!(config.ensure_valid().is_err());
        config.interface = "eth0".into();
        config.addresses.push(config.addresses[0].clone());
        assert!(config.ensure_valid().is_err());
        config.addresses.pop();
        for mac in ["ff:ff:ff:ff:ff:ff", "00:00:00:00:00:00", "02:1:02:03:04:05"] {
            config.gateway_mac = mac.into();
            assert!(config.ensure_valid().is_err());
        }
    }
}
