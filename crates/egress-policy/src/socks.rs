use crate::{Decision, DestinationDns, RuleAction, is_glob_match, is_host_pattern};
use anyhow::Result;
use firemage_outbound_types::OutboundConnection;
use ipnet::IpNet;
use serde::{Deserialize, Serialize};
use std::net::IpAddr;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SocksTransport {
    Tcp,
    Udp,
}

/// Presence permits UDP negotiation; it does not assert that the remote proxy supports it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SocksUdpOptions {
    // Only the host configuration can approve a relay beyond the connected control peer.
    #[serde(skip)]
    pub approved_relays: Vec<IpNet>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SocksDestination {
    Host { host: String },
    Network { cidr: IpNet },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SocksPortRange {
    pub first: u16,
    pub last: u16,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SocksRule {
    #[serde(skip)]
    pub upstream: Option<crate::UpstreamRoute>,
    #[serde(default)]
    pub action: RuleAction,
    pub transport: SocksTransport,
    pub destination: SocksDestination,
    pub ports: SocksPortRange,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<OutboundConnection>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_ips: Vec<IpNet>,
    #[serde(skip)]
    pub origin: Option<crate::RuleOrigin>,
}

impl SocksRule {
    pub fn validate(&self) -> Result<()> {
        firemage_errors::ensure_valid!(
            self.ports.first != 0 && self.ports.first <= self.ports.last,
            "invalid SOCKS destination port range"
        );
        if let SocksDestination::Host { host } = &self.destination {
            firemage_errors::ensure_valid!(
                is_host_pattern(host) && host.parse::<IpAddr>().is_err(),
                "SOCKS host selector must be a hostname pattern; use a network for IP destinations"
            );
        }
        firemage_errors::ensure_valid!(
            self.allowed_ips.len() <= 64,
            "too many SOCKS destination networks"
        );
        for net in &self.allowed_ips {
            firemage_network_types::canonical_net(*net)?;
        }
        if let SocksDestination::Network { cidr } = self.destination {
            firemage_network_types::canonical_net(cidr)?;
        }
        if self.action == RuleAction::Deny {
            firemage_errors::ensure_valid!(
                self.connection.is_none() && self.allowed_ips.is_empty(),
                "SOCKS deny rules cannot carry forwarding settings"
            );
        } else {
            let connection = self.connection.as_ref().ok_or_else(|| {
                firemage_errors::invalid!("SOCKS allow rules require an explicit connection")
            })?;
            connection.validate()?;
            if !self.allowed_ips.is_empty() {
                firemage_errors::ensure_valid!(
                    connection.dns != Some(DestinationDns::Proxy),
                    "SOCKS destination CIDRs require server DNS"
                );
            }
        }
        Ok(())
    }

    /// A hostname permission never authorizes an IP-only request, even if it resolved there before.
    pub fn is_match(&self, transport: SocksTransport, host: &str, port: u16) -> bool {
        self.transport == transport
            && port >= self.ports.first
            && port <= self.ports.last
            && match &self.destination {
                SocksDestination::Host { host: pattern } => {
                    host.parse::<IpAddr>().is_err() && is_glob_match(pattern, host)
                }
                SocksDestination::Network { cidr } => host.parse::<IpAddr>().is_ok_and(|ip| {
                    firemage_network_types::canonical_net(*cidr)
                        .is_ok_and(|cidr| cidr.contains(&ip.to_canonical()))
                }),
            }
    }
}

/// All denies apply before the first ordered allow; unmatched destinations are denied.
pub fn decide_socks(
    rules: &[SocksRule],
    transport: SocksTransport,
    host: &str,
    port: u16,
) -> Decision {
    let first = |action| {
        rules
            .iter()
            .position(|rule| rule.action == action && rule.is_match(transport, host, port))
    };
    if let Some(index) = first(RuleAction::Deny) {
        return Decision::Deny(Some(index));
    }
    first(RuleAction::Allow)
        .map(Decision::Allow)
        .unwrap_or(Decision::Deny(None))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SocksLimits {
    pub connections: u16,
    pub associations: u16,
    pub flows_per_association: u16,
    pub queued_datagrams: u16,
    pub idle_secs: u32,
    pub bytes_per_connection: u64,
}

impl Default for SocksLimits {
    fn default() -> Self {
        Self {
            connections: 64,
            associations: 16,
            flows_per_association: 16,
            queued_datagrams: 32,
            idle_secs: 300,
            bytes_per_connection: 1 << 30,
        }
    }
}

impl SocksLimits {
    pub fn validate(&self) -> Result<()> {
        firemage_errors::ensure_valid!(
            (1..=1024).contains(&self.connections),
            "invalid SOCKS connection limit"
        );
        firemage_errors::ensure_valid!(
            (1..=256).contains(&self.associations),
            "invalid SOCKS association limit"
        );
        firemage_errors::ensure_valid!(
            (1..=64).contains(&self.flows_per_association),
            "invalid SOCKS flow limit"
        );
        firemage_errors::ensure_valid!(
            (1..=256).contains(&self.queued_datagrams),
            "invalid SOCKS queue limit"
        );
        firemage_errors::ensure_valid!(
            (10..=86400).contains(&self.idle_secs),
            "invalid SOCKS idle timeout"
        );
        firemage_errors::ensure_valid!(
            (1024..=(1_u64 << 40)).contains(&self.bytes_per_connection),
            "invalid SOCKS byte limit"
        );
        Ok(())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SocksListener {
    pub port: u16,
    #[serde(default)]
    pub tcp: bool,
    #[serde(default)]
    pub udp: bool,
    #[serde(default)]
    pub limits: SocksLimits,
}

impl SocksListener {
    pub fn validate(&self) -> Result<()> {
        firemage_errors::ensure_valid!(
            self.port >= 1024 && self.port != firemage_network_types::CREDENTIAL_BROKER_PORT,
            "invalid or reserved SOCKS listener port"
        );
        firemage_errors::ensure_valid!(
            self.tcp || self.udp,
            "SOCKS listener must enable TCP or UDP"
        );
        self.limits.validate()
    }
}
