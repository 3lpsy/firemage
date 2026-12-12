use crate::{OutboundDnsDelegation, OwnerRef, ProxyRef};
use serde::Serialize;

/// Host patterns one owner's proxy may resolve, collected from the grants naming both.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct DelegatedHosts(Vec<String>);

impl DelegatedHosts {
    pub fn new(patterns: Vec<String>) -> anyhow::Result<Self> {
        for pattern in &patterns {
            ensure_pattern(pattern)?;
        }
        Ok(Self(patterns))
    }

    /// Daemon start refuses invalid grants; a pattern that is still invalid here is dropped.
    pub fn granted<'a>(
        grants: impl IntoIterator<Item = &'a OutboundDnsDelegation>,
        owner: &OwnerRef,
        proxy: &ProxyRef,
    ) -> Self {
        Self(
            grants
                .into_iter()
                .filter(|grant| grant.is_for(owner, proxy))
                .flat_map(|grant| &grant.hosts)
                .filter(|pattern| ensure_pattern(pattern).is_ok())
                .cloned()
                .collect(),
        )
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn is_allowed(&self, host: &str) -> bool {
        is_allowed(&self.0, host)
    }
}

pub(crate) fn ensure_pattern(pattern: &str) -> anyhow::Result<()> {
    let host = pattern.strip_prefix("*.").unwrap_or(pattern);
    firemage_errors::ensure_valid!(
        host.len() <= 253
            && host.parse::<std::net::IpAddr>().is_err()
            && host.contains('.')
            && host.split('.').all(|label| !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.bytes().all(|byte| byte.is_ascii_lowercase()
                    || byte.is_ascii_digit()
                    || byte == b'-')),
        "DNS delegation hosts must be lowercase DNS names or *.domain suffixes"
    );
    Ok(())
}

pub(crate) fn is_allowed(patterns: &[String], host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if host.parse::<std::net::IpAddr>().is_ok() {
        return false;
    }
    patterns
        .iter()
        .any(|pattern| match pattern.strip_prefix("*.") {
            Some(suffix) => host
                .strip_suffix(suffix)
                .is_some_and(|prefix| prefix.len() > 1 && prefix.ends_with('.')),
            None => pattern == &host,
        })
}
