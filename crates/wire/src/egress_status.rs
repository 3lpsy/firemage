use crate::HttpRule;
use serde::{Deserialize, Serialize};
use std::net::IpAddr;

/// Effective egress routes of one VM as the guest sees them.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EgressStatus {
    #[serde(default)]
    pub socks: Option<SocksStatus>,
    #[serde(default)]
    pub desired_generation: Option<EgressGeneration>,
    #[serde(default)]
    pub applied_generation: Option<EgressGeneration>,
    pub enabled: bool,
    pub active: bool,
    pub restricted_network: bool,
    pub gateway: Option<IpAddr>,
    #[serde(default)]
    pub gateways: Vec<IpAddr>,
    #[serde(default)]
    pub proxy_endpoints: Vec<String>,
    pub proxy_url: Option<String>,
    pub http_rules: Option<Vec<HttpRule>>,
    pub tunnels: Vec<EgressTunnelStatus>,
    pub http_routes: Vec<EgressRouteStatus>,
    pub ca_url: String,
    pub ca_fingerprint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EgressTunnelStatus {
    pub name: String,
    pub listen_port: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_host: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_port: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_unix: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub socket_status: Option<String>,
    pub endpoint: Option<String>,
    #[serde(default)]
    pub endpoints: Vec<String>,
    pub upstream: EgressRouteStatus,
}

/// One attached guest file as reported by `GET /v1/vms/{id}/attachments`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AttachmentView {
    #[serde(default)]
    pub attachment_id: Option<String>,
    #[serde(default)]
    pub refresh: Option<crate::AssetRefreshPolicy>,
    #[serde(default)]
    pub install: Option<crate::AssetInstallPolicy>,
    #[serde(default)]
    pub directory_mode: Option<crate::AssetDirectoryMode>,
    pub kind: String,
    pub name: String,
    pub destination: String,
    pub uid: u32,
    pub gid: u32,
    pub mode: u32,
}

/// A safe effective route summary. Credentials and CA contents are never returned.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EgressRouteStatus {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<crate::RuleOrigin>,
    pub mode: String,
    pub proxy_id: Option<String>,
    pub proxy_alias: Option<String>,
    pub url: Option<String>,
}

/// Owner-filtered host socket observation. Paths and host credentials are never exposed;
/// administrators also see the peer uid and whether it was configured or discovered.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnixTunnelGrantStatus {
    pub name: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer_uid: Option<u32>,
    /// `configured` or `discovered`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer_uid_source: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EgressGeneration {
    pub digest: String,
    pub policies: Vec<crate::PolicyRevision>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SocksStatus {
    pub configured: crate::SocksListener,
    pub endpoints: Vec<String>,
    pub tcp_enabled: bool,
    pub udp_enabled: bool,
    pub active_connections: usize,
    pub active_associations: usize,
    pub udp_startup_hold_secs: u64,
    pub rules: Vec<crate::SocksRule>,
    pub routes: Vec<EgressRouteStatus>,
}
