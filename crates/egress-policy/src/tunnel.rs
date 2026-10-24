use crate::UpstreamRoute;
use ipnet::IpNet;
use serde::{Deserialize, Serialize};

/// The destination is typed internally; portable policies retain the existing flat TCP fields.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TunnelDestination {
    Tcp { host: String, port: u16 },
    Unix { grant: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "WireTunnel", into = "WireTunnel")]
pub struct TcpTunnel {
    pub connection: Option<firemage_outbound_types::OutboundConnection>,
    pub origin: Option<crate::RuleOrigin>,
    pub upstream: Option<UpstreamRoute>,
    pub name: String,
    pub listen_port: u16,
    pub destination: TunnelDestination,
    pub allowed_ips: Vec<IpNet>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireTunnel {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    connection: Option<firemage_outbound_types::OutboundConnection>,
    #[serde(skip)]
    origin: Option<crate::RuleOrigin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    upstream: Option<UpstreamRoute>,
    name: String,
    listen_port: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    target_host: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    target_port: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    target_unix: Option<String>,
    #[serde(default)]
    allowed_ips: Vec<IpNet>,
}

impl TryFrom<WireTunnel> for TcpTunnel {
    type Error = &'static str;
    fn try_from(wire: WireTunnel) -> Result<Self, Self::Error> {
        let destination = match (wire.target_host, wire.target_port, wire.target_unix) {
            (Some(host), Some(port), None) => TunnelDestination::Tcp { host, port },
            (None, None, Some(grant)) if is_grant_name(&grant) => TunnelDestination::Unix { grant },
            _ => {
                return Err(
                    "select target_host and target_port, or a valid target_unix grant name",
                );
            }
        };
        Ok(Self {
            origin: wire.origin,
            connection: wire.connection,
            upstream: wire.upstream,
            name: wire.name,
            listen_port: wire.listen_port,
            destination,
            allowed_ips: wire.allowed_ips,
        })
    }
}

impl From<TcpTunnel> for WireTunnel {
    fn from(tunnel: TcpTunnel) -> Self {
        let (target_host, target_port, target_unix) = match tunnel.destination {
            TunnelDestination::Tcp { host, port } => (Some(host), Some(port), None),
            TunnelDestination::Unix { grant } => (None, None, Some(grant)),
        };
        Self {
            origin: tunnel.origin,
            connection: tunnel.connection,
            upstream: tunnel.upstream,
            name: tunnel.name,
            listen_port: tunnel.listen_port,
            target_host,
            target_port,
            target_unix,
            allowed_ips: tunnel.allowed_ips,
        }
    }
}

pub(crate) fn is_grant_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}
