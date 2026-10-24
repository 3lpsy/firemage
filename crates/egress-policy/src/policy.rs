use crate::TcpTunnel;
use ipnet::IpNet;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EgressPolicy {
    #[serde(skip)]
    pub socks_listener: Option<crate::SocksListener>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub socks: Vec<crate::SocksRule>,
    #[serde(skip)]
    pub sources: Vec<crate::PolicyRevision>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http: Option<HttpProxy>,
    #[serde(default)]
    pub tunnels: Vec<TcpTunnel>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HttpProxy {
    #[serde(default = "default_proxy_port")]
    pub port: u16,
    #[serde(default)]
    pub rules: Vec<HttpRule>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream_ca_pem: Option<String>,
}

fn default_proxy_port() -> u16 {
    3128
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HttpScheme {
    Http,
    Https,
}

impl HttpScheme {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Https => "https",
        }
    }
    pub fn default_port(self) -> u16 {
        match self {
            Self::Http => 80,
            Self::Https => 443,
        }
    }
}

/// Which request schemes a rule covers; `Any` is HTTP and HTTPS.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SchemeMatch {
    Http,
    Https,
    #[default]
    Any,
}

impl SchemeMatch {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Https => "https",
            Self::Any => "any",
        }
    }
    pub fn is_match(self, scheme: HttpScheme) -> bool {
        match self {
            Self::Http => scheme == HttpScheme::Http,
            Self::Https => scheme == HttpScheme::Https,
            Self::Any => true,
        }
    }
}

/// Deny rules override allow rules; a request no allow rule matches is denied too.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RuleAction {
    #[default]
    Allow,
    Deny,
}

impl RuleAction {
    pub fn is_allow(&self) -> bool {
        *self == Self::Allow
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Deny => "deny",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HttpRule {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<firemage_outbound_types::OutboundConnection>,
    #[serde(skip)]
    pub resolved: Option<crate::ResolvedHttpRule>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_identity: Option<firemage_managed_identity_types::HttpsClientIdentity>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub websocket: Option<crate::WebSocketOptions>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream: Option<crate::UpstreamRoute>,
    #[serde(default, skip_serializing_if = "RuleAction::is_allow")]
    pub action: RuleAction,
    #[serde(default)]
    pub headers: std::collections::BTreeMap<String, firemage_request_signing::ValueSource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signing: Option<firemage_request_signing::SigningConfig>,
    /// Hostname or IP; `*` matches any run of characters (`*.example.com`, `*`).
    pub host: String,
    /// Destination port; unset means the scheme's default (80 or 443).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(default)]
    pub scheme: SchemeMatch,
    /// Upper-case method globs (`GET`, `P*`, `*`); empty means every standard method.
    #[serde(default)]
    pub methods: Vec<String>,
    #[serde(default = "default_path")]
    pub path_prefix: String,
    #[serde(default)]
    pub allowed_ips: Vec<IpNet>,
    /// HTTP response-header or complete WebSocket handshake budget; unset uses the default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_secs: Option<u32>,
    /// Client labels (the proxy URL username) the rule applies to; empty matches every request.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clients: Vec<String>,
    /// Real destination of an exact virtual `host`; DNS, `allowed_ips`, TLS and `Host` use it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rewrite_host: Option<String>,
}

fn default_path() -> String {
    "/".into()
}

impl EgressPolicy {
    pub fn is_socks_transport_enabled(&self, transport: crate::SocksTransport) -> bool {
        self.socks_listener
            .as_ref()
            .is_some_and(|listener| match transport {
                crate::SocksTransport::Tcp => listener.tcp,
                crate::SocksTransport::Udp => listener.udp,
            })
            && self
                .socks
                .iter()
                .any(|rule| rule.action == RuleAction::Allow && rule.transport == transport)
    }
    pub fn ports(&self) -> Vec<u16> {
        self.http
            .iter()
            .map(|p| p.port)
            .chain(self.tunnels.iter().map(|t| t.listen_port))
            .chain(
                self.socks_listener
                    .iter()
                    .filter(|_| {
                        self.is_socks_transport_enabled(crate::SocksTransport::Tcp)
                            || self.is_socks_transport_enabled(crate::SocksTransport::Udp)
                    })
                    .map(|listener| listener.port),
            )
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpstreamProxy {
    /// Runtime-owned reference resolved with proxy authentication for each connection.
    #[serde(skip)]
    pub ca_secret: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub udp: Option<crate::SocksUdpOptions>,
    pub url: String,
    /// Missing legacy settings preserve proxy-side DNS; new resources select it explicitly.
    #[serde(default = "legacy_proxy_dns")]
    pub dns: crate::DestinationDns,
    /// Host-owned destination grants, populated only by runtime route resolution.
    #[serde(skip)]
    pub delegated_dns_hosts: crate::DelegatedHosts,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<firemage_request_signing::ValueSource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<firemage_request_signing::ValueSource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ca_pem: Option<String>,
}

impl EgressPolicy {
    pub fn secret_names(&self) -> Vec<&str> {
        let mut sources = Vec::new();
        if let Some(http) = &self.http {
            for rule in &http.rules {
                sources.extend(rule.headers.values());
                if let Some(signing) = &rule.signing {
                    sources.extend(signing.sources());
                }
            }
        }
        for route in self.upstream_routes().flatten() {
            if let crate::UpstreamRoute::Inline { proxy } = route {
                sources.extend(proxy.username.iter());
                sources.extend(proxy.password.iter());
            }
        }
        let mut names: Vec<_> = sources
            .into_iter()
            .filter_map(|source| source.secret_name())
            .collect();
        names.extend(
            self.upstream_routes()
                .flatten()
                .filter_map(|route| match route {
                    crate::UpstreamRoute::Inline { proxy } => proxy.ca_secret.as_deref(),
                    _ => None,
                }),
        );
        names.sort_unstable();
        names.dedup();
        names
    }
}

fn legacy_proxy_dns() -> crate::DestinationDns {
    crate::DestinationDns::Proxy
}

impl EgressPolicy {
    pub fn provider_references(&self) -> Vec<&str> {
        self.http
            .iter()
            .flat_map(|http| &http.rules)
            .filter_map(|rule| rule.signing.as_ref())
            .filter_map(|signing| signing.provider_reference())
            .collect()
    }
}
