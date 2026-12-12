use crate::{EgressPolicy, HttpRule, RuleAction, SchemeMatch};
use anyhow::Result;
use std::{collections::HashSet, net::IpAddr};

impl EgressPolicy {
    pub fn validate(&self) -> Result<()> {
        firemage_errors::ensure_valid!(
            self.socks.len() <= 256,
            "at most 256 SOCKS rules are supported"
        );
        for rule in &self.socks {
            rule.validate()?;
        }
        if let Some(listener) = &self.socks_listener {
            listener.validate()?;
        }
        for upstream in self.upstream_routes().flatten() {
            upstream.validate()?;
        }
        firemage_errors::ensure_valid!(
            self.tunnels.len() <= 64,
            "at most 64 TCP tunnels are supported"
        );
        let mut ports = HashSet::new();
        for port in self.ports() {
            firemage_errors::ensure_valid!(
                port >= 1024,
                "egress listener ports must be at least 1024"
            );
            firemage_errors::ensure_valid!(
                port != firemage_network_types::CREDENTIAL_BROKER_PORT,
                "port 39022 is reserved for the managed credential broker; choose another egress listener port"
            );
            firemage_errors::ensure_valid!(
                ports.insert(port),
                "egress listener ports must be unique"
            );
        }
        if let Some(http) = &self.http {
            firemage_errors::ensure_valid!(
                http.rules.len() <= 256,
                "at most 256 HTTP rules are supported"
            );
            if let Some(pem) = &http.upstream_ca_pem {
                firemage_errors::ensure_valid!(
                    pem.len() <= 65536
                        && pem.contains("-----BEGIN CERTIFICATE-----")
                        && !pem.contains("PRIVATE KEY"),
                    "upstream CA must contain public PEM certificates"
                );
            }
            for rule in &http.rules {
                rule.validate()?;
            }
        }
        let mut names = HashSet::new();
        for tunnel in &self.tunnels {
            ensure_connection(
                tunnel.connection.as_ref(),
                tunnel.upstream.as_ref(),
                &tunnel.allowed_ips,
            )?;
            for net in &tunnel.allowed_ips {
                firemage_network_types::canonical_net(*net)?;
            }
            firemage_errors::ensure_valid!(
                !tunnel.name.is_empty()
                    && tunnel.name.len() <= 64
                    && tunnel
                        .name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
                "tunnel names use 1-64 letters, numbers, hyphens or underscores"
            );
            firemage_errors::ensure_valid!(
                names.insert(&tunnel.name),
                "tunnel names must be unique"
            );
            match &tunnel.destination {
                crate::TunnelDestination::Tcp { host, port } => {
                    firemage_errors::ensure_valid!(is_host(host), "invalid tunnel target host");
                    firemage_errors::ensure_valid!(*port > 0, "tunnel target port must be nonzero");
                }
                crate::TunnelDestination::Unix { grant } => {
                    firemage_errors::ensure_valid!(
                        crate::tunnel::is_grant_name(grant),
                        "invalid Unix grant name"
                    );
                    firemage_errors::ensure_valid!(
                        tunnel.allowed_ips.is_empty(),
                        "Unix tunnels cannot filter IP addresses"
                    );
                    firemage_errors::ensure_valid!(
                        matches!(tunnel.upstream, None | Some(crate::UpstreamRoute::Direct))
                            && tunnel
                                .connection
                                .as_ref()
                                .is_none_or(|connection| connection.route.is_direct()),
                        "Unix tunnels require direct routing"
                    );
                }
            }
        }
        Ok(())
    }
}

impl EgressPolicy {
    /// Ensures every rule injecting credentials names its scheme. Not part of `validate`: `any`
    /// rules stay valid, and the proxy injects their credentials over HTTPS only.
    pub fn ensure_explicit_credential_schemes(&self) -> Result<()> {
        for rule in self.http.iter().flat_map(|http| &http.rules) {
            firemage_errors::ensure_valid!(
                rule.scheme != SchemeMatch::Any
                    || (rule.headers.is_empty() && rule.signing.is_none()),
                "rules with headers or signing must set scheme to https, or http to allow plaintext credentials"
            );
        }
        Ok(())
    }
}

impl HttpRule {
    fn validate(&self) -> Result<()> {
        ensure_connection(
            self.connection.as_ref(),
            self.upstream.as_ref(),
            &self.allowed_ips,
        )?;
        firemage_request_signing::validate(&self.headers, self.signing.as_ref())?;
        if let Some(identity) = &self.client_identity {
            firemage_errors::ensure_valid!(
                self.action == RuleAction::Allow
                    && self.scheme == SchemeMatch::Https
                    && !self.host.contains('*'),
                "client certificates require an exact HTTPS allow rule"
            );
            firemage_managed_identity_types::ensure_identity_id(&identity.identity_id)?;
            if let Some(trust) = &identity.server_trust_id {
                firemage_managed_identity_types::ensure_identity_id(trust)?;
            }
        }
        self.ensure_websocket()?;
        self.ensure_clients()?;
        self.ensure_rewrite()?;
        for net in &self.allowed_ips {
            firemage_network_types::canonical_net(*net)?;
        }
        firemage_errors::ensure_valid!(
            self.action == RuleAction::Allow
                || (self.upstream.is_none() && self.connection.is_none()),
            "deny rules cannot select an upstream route"
        );
        firemage_errors::ensure_valid!(
            self.action == RuleAction::Allow || (self.headers.is_empty() && self.signing.is_none()),
            "deny rules cannot inject headers or sign requests"
        );
        firemage_errors::ensure_valid!(
            is_host_pattern(&self.host),
            "HTTP rules require a hostname, IP address or * pattern"
        );
        firemage_errors::ensure_valid!(self.port != Some(0), "HTTP rule port must be nonzero");
        firemage_errors::ensure_valid!(
            self.path_prefix.starts_with('/')
                && self.path_prefix.len() <= 2048
                && !self.path_prefix.bytes().any(|b| b <= 32
                    || b == b'\\'
                    || b == b'?'
                    || b == b'#'
                    || b == b'%')
                && !self.path_prefix.split('/').any(|p| p == "." || p == ".."),
            "invalid HTTP path prefix"
        );
        firemage_errors::ensure_valid!(
            self.methods.len() <= 16,
            "at most 16 method patterns per rule"
        );
        for method in &self.methods {
            firemage_errors::ensure_valid!(
                !method.is_empty()
                    && method.len() <= 16
                    && method.bytes().all(|b| b.is_ascii_uppercase() || b == b'*'),
                "HTTP method patterns use upper-case letters and * only"
            );
        }
        firemage_errors::ensure_valid!(
            self.timeout_secs
                .is_none_or(|secs| crate::UPSTREAM_TIMEOUT_SECS.contains(&secs)),
            "HTTP rule timeout_secs must be between {} and {}",
            crate::UPSTREAM_TIMEOUT_SECS.start(),
            crate::UPSTREAM_TIMEOUT_SECS.end()
        );
        Ok(())
    }
}

/// Exact hostnames and IPs; hostname labels may also contain `*` (`*.example.com`, `*`).
pub fn is_host_pattern(host: &str) -> bool {
    host.parse::<IpAddr>().is_ok() || is_host_labels(host, true)
}

pub(crate) fn is_host(host: &str) -> bool {
    host.parse::<IpAddr>().is_ok() || is_host_labels(host, false)
}

fn is_host_labels(host: &str, wildcards: bool) -> bool {
    !host.is_empty()
        && host.len() <= 253
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || (wildcards && b == b'*'))
        })
}

impl crate::UpstreamProxy {
    pub fn validate(&self) -> Result<()> {
        let url = url::Url::parse(&self.url)?;
        if let Some(udp) = &self.udp {
            firemage_errors::ensure_valid!(
                url.scheme() == "socks5",
                "UDP requires a SOCKS5 upstream"
            );
            firemage_errors::ensure_valid!(
                udp.approved_relays.len() <= 64,
                "too many approved SOCKS5 relay networks"
            );
            for net in &udp.approved_relays {
                firemage_network_types::canonical_net(*net)?;
            }
        }
        firemage_errors::ensure_valid!(
            matches!(url.scheme(), "http" | "https" | "socks5")
                && url.host_str().is_some()
                && url.username().is_empty()
                && url.password().is_none()
                && url.path().trim_matches('/').is_empty()
                && url.query().is_none()
                && url.fragment().is_none(),
            "upstream proxy must be an HTTP, HTTPS or SOCKS5 URL without embedded credentials or paths"
        );
        firemage_errors::ensure_valid!(
            url.port_or_known_default().is_some() || url.scheme() == "socks5",
            "invalid upstream proxy port"
        );
        firemage_errors::ensure_valid!(
            self.username.is_some() == self.password.is_some(),
            "upstream proxy username and password must be set together"
        );
        for source in self.username.iter().chain(self.password.iter()) {
            firemage_request_signing::ensure_source(source)?;
        }
        if let Some(password) = &self.password {
            firemage_errors::ensure_valid!(
                matches!(password, crate::ValueSource::Secret {prefix, ..} if prefix.is_empty()),
                "upstream passwords must reference a named secret without a prefix"
            );
        }
        firemage_errors::ensure_valid!(
            url.port() != Some(0),
            "upstream proxy port must be nonzero"
        );
        if let Some(pem) = &self.ca_pem {
            firemage_errors::ensure_valid!(
                pem.len() <= 65536
                    && pem.contains("-----BEGIN CERTIFICATE-----")
                    && !pem.contains("PRIVATE KEY"),
                "proxy CA must contain public certificates"
            );
        }
        Ok(())
    }
}

fn ensure_connection(
    connection: Option<&firemage_outbound_types::OutboundConnection>,
    upstream: Option<&crate::UpstreamRoute>,
    allowed_ips: &[ipnet::IpNet],
) -> Result<()> {
    if let Some(connection) = connection {
        firemage_errors::ensure_valid!(
            upstream.is_none(),
            "choose connection or legacy upstream, not both"
        );
        connection.validate()?;
        firemage_errors::ensure_valid!(
            allowed_ips.is_empty() || connection.dns != Some(crate::DestinationDns::Proxy),
            "CIDR-filtered rules require server DNS"
        );
    }
    Ok(())
}
