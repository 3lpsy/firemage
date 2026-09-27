use crate::{EgressPolicy, HttpRule, RuleAction};
use anyhow::{Result, ensure};
use std::{collections::HashSet, net::IpAddr};

impl EgressPolicy {
    pub fn validate(&self) -> Result<()> {
        if let Some(upstream) = &self.upstream {
            upstream.validate()?;
        }
        ensure!(
            self.tunnels.len() <= 64,
            "at most 64 TCP tunnels are supported"
        );
        let mut ports = HashSet::new();
        for port in self.ports() {
            ensure!(port >= 1024, "egress listener ports must be at least 1024");
            ensure!(ports.insert(port), "egress listener ports must be unique");
        }
        if let Some(http) = &self.http {
            ensure!(
                http.rules.len() <= 256,
                "at most 256 HTTP rules are supported"
            );
            if let Some(pem) = &http.upstream_ca_pem {
                ensure!(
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
            ensure!(
                !tunnel.name.is_empty()
                    && tunnel.name.len() <= 64
                    && tunnel
                        .name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
                "tunnel names use 1-64 letters, numbers, hyphens or underscores"
            );
            ensure!(names.insert(&tunnel.name), "tunnel names must be unique");
            ensure!(is_host(&tunnel.target_host), "invalid tunnel target host");
            ensure!(tunnel.target_port > 0, "tunnel target port must be nonzero");
        }
        Ok(())
    }
}

impl HttpRule {
    fn validate(&self) -> Result<()> {
        firemage_request_signing::validate(&self.headers, self.signing.as_ref())?;
        ensure!(
            self.action == RuleAction::Allow || (self.headers.is_empty() && self.signing.is_none()),
            "deny rules cannot inject headers or sign requests"
        );
        ensure!(
            is_host_pattern(&self.host),
            "HTTP rules require a hostname, IP address or * pattern"
        );
        ensure!(self.port != Some(0), "HTTP rule port must be nonzero");
        ensure!(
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
        ensure!(
            self.methods.len() <= 16,
            "at most 16 method patterns per rule"
        );
        for method in &self.methods {
            ensure!(
                !method.is_empty()
                    && method.len() <= 16
                    && method.bytes().all(|b| b.is_ascii_uppercase() || b == b'*'),
                "HTTP method patterns use upper-case letters and * only"
            );
        }
        ensure!(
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
fn is_host_pattern(host: &str) -> bool {
    host.parse::<IpAddr>().is_ok() || is_host_labels(host, true)
}

fn is_host(host: &str) -> bool {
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
        ensure!(
            matches!(url.scheme(), "http" | "https" | "socks5")
                && url.host_str().is_some()
                && url.username().is_empty()
                && url.password().is_none()
                && url.path().trim_matches('/').is_empty()
                && url.query().is_none()
                && url.fragment().is_none(),
            "upstream proxy must be an HTTP, HTTPS or SOCKS5 URL without embedded credentials or paths"
        );
        ensure!(
            url.port_or_known_default().is_some() || url.scheme() == "socks5",
            "invalid upstream proxy port"
        );
        ensure!(
            self.username.is_some() == self.password.is_some(),
            "upstream proxy username and password must be set together"
        );
        for source in self.username.iter().chain(self.password.iter()) {
            firemage_request_signing::ensure_source(source)?;
        }
        if let Some(password) = &self.password {
            ensure!(
                matches!(password, crate::ValueSource::Secret {prefix, ..} if prefix.is_empty()),
                "upstream passwords must reference a named secret without a prefix"
            );
        }
        ensure!(url.port() != Some(0), "upstream proxy port must be nonzero");
        if let Some(pem) = &self.ca_pem {
            ensure!(
                pem.len() <= 65536
                    && pem.contains("-----BEGIN CERTIFICATE-----")
                    && !pem.contains("PRIVATE KEY"),
                "proxy CA must contain public certificates"
            );
        }
        Ok(())
    }
}
