pub use firemage_network_types::{
    AddressFamily, GuestGateway, NetworkIdentity, NetworkSetup, SetupAddress, ensure_mac,
};
use ipnet::{Ipv4Net, Ipv6Net};
use serde::{Deserialize, Serialize};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
#[cfg(test)]
mod tests;
mod validation;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NetworkSpec {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subnet: Option<Ipv4Net>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gateway: Option<Ipv4Addr>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subnet6: Option<Ipv6Net>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gateway6: Option<Ipv6Addr>,
    #[serde(default)]
    pub policy: NetworkPolicy,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Network {
    pub id: String,
    /// VMs the caller may see that attach this network; list and get fill it in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vm_count: Option<u64>,
    #[serde(flatten)]
    pub spec: NetworkSpec,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "kebab-case", deny_unknown_fields)]
pub enum NetworkPolicy {
    #[default]
    Isolated,
    HostOnly {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        address: Option<Ipv4Addr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        address6: Option<Ipv6Addr>,
    },
    FiremageOnly,
    Unrestricted,
}
impl NetworkPolicy {
    pub fn host_addresses(&self) -> Vec<IpAddr> {
        match self {
            Self::HostOnly { address, address6 } => address
                .iter()
                .copied()
                .map(IpAddr::V4)
                .chain(address6.iter().copied().map(IpAddr::V6))
                .collect(),
            _ => Vec::new(),
        }
    }
}
impl NetworkSpec {
    pub fn gateways(&self) -> Vec<IpAddr> {
        self.gateway
            .iter()
            .copied()
            .map(IpAddr::V4)
            .chain(self.gateway6.iter().copied().map(IpAddr::V6))
            .collect()
    }
    pub fn is_same_topology(&self, other: &Self) -> bool {
        self.subnet.map(|net| net.trunc()) == other.subnet.map(|net| net.trunc())
            && self.gateway == other.gateway
            && self.subnet6.map(|net| net.trunc()) == other.subnet6.map(|net| net.trunc())
            && self.gateway6 == other.gateway6
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NetworkAttachment {
    pub network: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<Ipv4Addr>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address6: Option<Ipv6Addr>,
    /// Omitted fields are assigned by the server; stored specs always carry them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mac: Option<String>,
}
impl NetworkAttachment {
    /// An attachment whose addresses and MAC the server assigns.
    pub fn unassigned(network: String) -> Self {
        Self {
            network,
            address: None,
            address6: None,
            mac: None,
        }
    }
    pub fn ensure_service_family(&self, family: crate::GuestFamily) -> anyhow::Result<()> {
        firemage_errors::ensure_valid!(
            match family {
                crate::GuestFamily::Auto => self.address.is_some() || self.address6.is_some(),
                crate::GuestFamily::Ipv4 => self.address.is_some(),
                crate::GuestFamily::Ipv6 => self.address6.is_some(),
            },
            "service guest address family is not enabled on the VM"
        );
        Ok(())
    }
    pub fn addresses(&self) -> Vec<IpAddr> {
        self.address
            .iter()
            .copied()
            .map(IpAddr::V4)
            .chain(self.address6.iter().copied().map(IpAddr::V6))
            .collect()
    }
    /// The guest MAC of a resolved attachment.
    pub fn mac(&self) -> anyhow::Result<&str> {
        self.mac
            .as_deref()
            .ok_or_else(|| firemage_errors::invalid!("network attachment has no MAC address"))
    }
    /// Checks only the fields present; the server assigns omitted addresses and MAC.
    pub fn ensure_input_valid(&self) -> anyhow::Result<()> {
        crate::ensure_name(&self.network)?;
        if let Some(mac) = &self.mac {
            firemage_network_types::ensure_mac(mac)?;
        }
        if let Some(address) = self.address6 {
            firemage_network_types::ensure_native_ipv6(address)?;
        }
        Ok(())
    }
    /// True when an address family or the MAC is left for the server to assign.
    pub fn is_partial(&self, network: &NetworkSpec) -> bool {
        self.mac.is_none()
            || (network.subnet.is_some() && self.address.is_none())
            || (network.subnet6.is_some() && self.address6.is_none())
    }
}
