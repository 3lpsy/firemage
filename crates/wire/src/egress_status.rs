use crate::{HttpRule, UpstreamProxy};
use serde::{Deserialize, Serialize};
use std::net::Ipv4Addr;

/// Effective egress routes of one VM as the guest sees them.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EgressStatus {
    pub enabled: bool,
    pub active: bool,
    pub restricted_network: bool,
    pub gateway: Option<Ipv4Addr>,
    pub proxy_url: Option<String>,
    pub http_rules: Option<Vec<HttpRule>>,
    pub tunnels: Vec<EgressTunnelStatus>,
    pub upstream: Option<UpstreamProxy>,
    pub ca_url: String,
    pub ca_fingerprint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EgressTunnelStatus {
    pub name: String,
    pub listen_port: u16,
    pub target_host: String,
    pub target_port: u16,
    pub endpoint: Option<String>,
}

/// One attached guest file as reported by `GET /v1/vms/{id}/attachments`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AttachmentView {
    pub kind: String,
    pub name: String,
    pub destination: String,
    pub uid: u32,
    pub gid: u32,
    pub mode: u32,
}
