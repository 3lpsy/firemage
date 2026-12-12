use anyhow::Result;
use std::net::IpAddr;

/// A host-validated guest/gateway pair; this capability cannot be deserialized.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GuestGateway {
    guest: IpAddr,
    gateway: IpAddr,
}
impl GuestGateway {
    pub fn new(guest: IpAddr, gateway: IpAddr) -> Result<Self> {
        firemage_errors::ensure_valid!(
            guest.is_ipv4() == gateway.is_ipv4(),
            "guest and gateway families differ"
        );
        firemage_errors::ensure_valid!(
            guest == guest.to_canonical() && gateway == gateway.to_canonical(),
            "mapped addresses are not managed identities"
        );
        firemage_errors::ensure_valid!(
            guest != gateway
                && !guest.is_unspecified()
                && !gateway.is_unspecified()
                && !guest.is_multicast()
                && !gateway.is_multicast(),
            "invalid guest/gateway identity"
        );
        if let IpAddr::V6(guest) = guest {
            crate::ensure_native_ipv6(guest)?;
        }
        if let IpAddr::V6(gateway) = gateway {
            crate::ensure_native_ipv6(gateway)?;
        }
        Ok(Self { guest, gateway })
    }
    pub fn guest(self) -> IpAddr {
        self.guest
    }
    pub fn gateway(self) -> IpAddr {
        self.gateway
    }
    pub fn is_ipv6(self) -> bool {
        self.guest.is_ipv6()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetworkIdentity(Vec<GuestGateway>);
impl NetworkIdentity {
    pub fn new(mut pairs: Vec<GuestGateway>) -> Result<Self> {
        firemage_errors::ensure_valid!(
            !pairs.is_empty() && pairs.len() <= 2,
            "network needs one or two address families"
        );
        pairs.sort_unstable();
        firemage_errors::ensure_valid!(
            pairs.len() == 1 || pairs[0].is_ipv6() != pairs[1].is_ipv6(),
            "duplicate network family"
        );
        Ok(Self(pairs))
    }
    pub fn pairs(&self) -> &[GuestGateway] {
        &self.0
    }
    pub fn primary(&self) -> GuestGateway {
        self.0[0]
    }
    pub fn for_ipv6(&self, ipv6: bool) -> Option<GuestGateway> {
        self.0.iter().find(|pair| pair.is_ipv6() == ipv6).copied()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AddressFamily {
    #[default]
    Ipv4,
    Ipv6,
}
impl AddressFamily {
    pub fn is_ipv6(self) -> bool {
        self == Self::Ipv6
    }
    pub fn of(address: IpAddr) -> Self {
        if address.is_ipv6() {
            Self::Ipv6
        } else {
            Self::Ipv4
        }
    }
}
