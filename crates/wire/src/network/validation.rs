use super::*;
use anyhow::{Result, ensure};
use firemage_network_types::is_managed_ipv6;

impl NetworkSpec {
    pub fn validate(&self) -> Result<()> {
        crate::ensure_name(&self.name)?;
        ensure!(
            self.subnet.is_some() == self.gateway.is_some(),
            "IPv4 requires both subnet and gateway"
        );
        ensure!(
            self.subnet6.is_some() == self.gateway6.is_some(),
            "IPv6 requires both subnet6 and gateway6"
        );
        ensure!(
            self.subnet.is_some() || self.subnet6.is_some(),
            "network requires an IPv4 or IPv6 subnet and gateway"
        );
        if let (Some(subnet), Some(gateway)) = (self.subnet, self.gateway) {
            ensure!(
                subnet.prefix_len() <= 30
                    && subnet.contains(&gateway)
                    && gateway != subnet.network()
                    && gateway != subnet.broadcast(),
                "gateway must be a usable address in subnet"
            );
        }
        if let (Some(subnet), Some(gateway)) = (self.subnet6, self.gateway6) {
            let last = Ipv6Addr::from(
                u128::from(subnet.network()) | (u128::MAX >> subnet.prefix_len().min(127)),
            );
            ensure!(
                (1..=126).contains(&subnet.prefix_len())
                    && is_managed_ipv6(subnet.network())
                    && is_managed_ipv6(last)
                    && ((subnet.network().segments()[0] & 0xe000 == 0x2000
                        && last.segments()[0] & 0xe000 == 0x2000)
                        || (subnet.network().segments()[0] & 0xfe00 == 0xfc00
                            && last.segments()[0] & 0xfe00 == 0xfc00))
                    && !subnet.contains(&"2001::".parse::<Ipv6Addr>().expect("constant IPv6"))
                    && !subnet.contains(&"2002::".parse::<Ipv6Addr>().expect("constant IPv6")),
                "subnet6 must be a native unicast allocation pool with prefix 1 through 126"
            );
            ensure!(
                subnet.contains(&gateway)
                    && gateway != subnet.network()
                    && is_managed_ipv6(gateway),
                "gateway6 must be a usable native address in subnet6"
            );
        }
        if let NetworkPolicy::HostOnly { address, address6 } = self.policy {
            ensure!(
                address.is_some() || address6.is_some(),
                "host-only requires a host address"
            );
            ensure!(
                address.is_none() || self.subnet.is_some(),
                "IPv4 host target requires IPv4 networking"
            );
            ensure!(
                address6.is_none() || self.subnet6.is_some(),
                "IPv6 host target requires IPv6 networking"
            );
            if let Some(address) = address6 {
                firemage_network_types::ensure_native_ipv6(address)?;
            }
        }
        Ok(())
    }
    /// Checks the attachment's present fields against this network; omitted ones are assigned later.
    pub fn ensure_attachable(&self, attachment: &NetworkAttachment) -> Result<()> {
        self.validate()?;
        attachment.ensure_input_valid()?;
        ensure!(
            (attachment.address.is_none() || self.subnet.is_some())
                && (attachment.address6.is_none() || self.subnet6.is_some()),
            "guest addresses must match the network's enabled families"
        );
        if let (Some(subnet), Some(guest)) = (self.subnet, attachment.address) {
            ensure!(
                subnet.contains(&guest) && guest != subnet.network() && guest != subnet.broadcast(),
                "VM address must be usable in subnet and differ from gateway"
            );
        }
        if let (Some(subnet), Some(guest)) = (self.subnet6, attachment.address6) {
            ensure!(
                subnet.contains(&guest) && guest != subnet.network(),
                "VM address6 must be usable in subnet6 and differ from gateway6"
            );
        }
        Ok(())
    }
    /// Requires one guest address per enabled family and a MAC.
    pub fn ensure_resolved(&self, attachment: &NetworkAttachment) -> Result<()> {
        ensure!(
            !attachment.is_partial(self),
            "network attachment needs a guest address for each enabled family and a MAC"
        );
        Ok(())
    }
    pub fn identity(&self, attachment: &NetworkAttachment) -> Result<NetworkIdentity> {
        self.ensure_attachable(attachment)?;
        self.ensure_resolved(attachment)?;
        let mut pairs = Vec::new();
        if let (Some(gateway), Some(guest)) = (self.gateway, attachment.address) {
            pairs.push(GuestGateway::new(guest.into(), gateway.into())?);
        }
        if let (Some(gateway), Some(guest)) = (self.gateway6, attachment.address6) {
            pairs.push(GuestGateway::new(guest.into(), gateway.into())?);
        }
        NetworkIdentity::new(pairs)
    }
}
