use crate::*;
use std::collections::BTreeSet;

pub fn ensure_service_name(value: &str) -> Result<(), String> {
    if value.is_empty()
        || value.len() > 64
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err("name must contain 1-64 letters, digits, underscores or hyphens".into());
    }
    Ok(())
}
pub fn normalize_hostname(value: &str) -> Result<String, String> {
    let value = value.to_ascii_lowercase();
    if value.is_empty()
        || value.len() > 253
        || value.parse::<std::net::IpAddr>().is_ok()
        || value.split('.').any(|label| {
            label.is_empty()
                || label.len() > 63
                || !label.as_bytes()[0].is_ascii_alphanumeric()
                || !label.as_bytes()[label.len() - 1].is_ascii_alphanumeric()
                || !label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
        || value.bytes().all(|b| b.is_ascii_digit() || b == b'.')
    {
        return Err("invalid exact service hostname".into());
    }
    Ok(value)
}
impl ServiceMapDefinition {
    pub fn normalize(&mut self) -> Result<(), String> {
        for route in &mut self.routes {
            for host in &mut route.hostnames {
                *host = normalize_hostname(host)?;
            }
        }
        let tls = match &mut self.listener {
            ServiceListener::TlsStream { tls, .. }
            | ServiceListener::Http { tls: Some(tls), .. } => Some(tls),
            _ => None,
        };
        if let Some(tls) = tls {
            for identity in &mut tls.identities {
                for host in &mut identity.hostnames {
                    *host = normalize_hostname(host)?;
                }
            }
        }
        self.ensure_valid()
    }
    pub fn ensure_valid(&self) -> Result<(), String> {
        ensure_service_name(&self.alias)?;
        self.limits.ensure_valid()?;
        let bind = self.listener.bind();
        if bind.port == 0
            || bind.address.is_multicast()
            || matches!(bind.address,std::net::IpAddr::V4(v) if v.is_broadcast())
        {
            return Err("invalid service bind address or port".into());
        }
        if self.routes.is_empty()
            || self.routes.len() > 64
            || (!self.listener.is_hostname_routed() && self.routes.len() != 1)
        {
            return Err(
                "service listener requires 1-64 routes; raw modes require exactly one".into(),
            );
        }
        let mut ids = BTreeSet::new();
        let mut names = BTreeSet::new();
        let mut hosts = BTreeSet::new();
        for route in &self.routes {
            uuid::Uuid::parse_str(&route.id).map_err(|_| "invalid service route UUID")?;
            ensure_service_name(&route.name)?;
            if !ids.insert(&route.id) || !names.insert(&route.name) || route.guest_port == 0 {
                return Err("duplicate route or invalid guest port".into());
            }
            if route.hostnames.len() > 64
                || route.hostnames.is_empty() == self.listener.is_hostname_routed()
            {
                return Err(
                    "hostname routes require exact names; raw routes forbid hostnames".into(),
                );
            }
            for host in &route.hostnames {
                if normalize_hostname(host)? != *host || !hosts.insert(host) {
                    return Err("service hostnames must be normalized and unique".into());
                }
            }
            if route.websocket && !matches!(self.listener, ServiceListener::Http { .. }) {
                return Err("WebSocket applies only to HTTP service routes".into());
            }
            if let ServiceBackend::Tls { server_name, trust } = &route.backend {
                if matches!(
                    self.listener,
                    ServiceListener::Udp { .. } | ServiceListener::TlsPassthrough { .. }
                ) {
                    return Err("UDP and TLS passthrough require plain backend transport".into());
                }
                if server_name.parse::<std::net::IpAddr>().is_err() {
                    normalize_hostname(server_name)?;
                }
                match trust {
                    ServiceTlsTrust::Ca { certificate } => {
                        ensure_service_name(&certificate.secret)?
                    }
                    ServiceTlsTrust::CertificatePin { sha256 }
                    | ServiceTlsTrust::PublicKeyPin { sha256 }
                        if sha256.len() != 64 || !sha256.bytes().all(|b| b.is_ascii_hexdigit()) =>
                    {
                        return Err("TLS pin requires 64 SHA-256 hex digits".into());
                    }
                    _ => {}
                }
            }
        }
        if let Some(tls) = self.listener.tls() {
            if tls.identities.is_empty() || tls.identities.len() > 32 {
                return Err("TLS requires 1-32 identities".into());
            }
            let mut covered = BTreeSet::new();
            for identity in &tls.identities {
                ensure_service_name(&identity.certificate.secret)?;
                ensure_service_name(&identity.private_key.secret)?;
                if identity.hostnames.is_empty() || identity.hostnames.len() > 64 {
                    return Err("TLS identity requires exact hostnames".into());
                }
                for host in &identity.hostnames {
                    if normalize_hostname(host)? != *host
                        || !hosts.contains(host)
                        || !covered.insert(host)
                    {
                        return Err("TLS identity names must uniquely cover service routes".into());
                    }
                }
            }
            if covered != hosts {
                return Err("TLS identities do not cover all routes".into());
            }
        }
        if let ServiceListener::TlsStream { alpn, .. } = &self.listener {
            let mut protocols = BTreeSet::new();
            if alpn.len() > 16
                || alpn.iter().any(|v| {
                    v.is_empty()
                        || v.len() > 255
                        || !v.bytes().all(|b| b.is_ascii_graphic())
                        || !protocols.insert(v)
                })
            {
                return Err("invalid TLS ALPN protocols".into());
            }
        }
        Ok(())
    }
}
