use crate::{is_host_address, is_public_destination, is_routable_destination};
use firemage_egress_policy::is_glob_match;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use std::{
    collections::BTreeSet,
    net::{IpAddr, SocketAddr},
    sync::Arc,
};

/// Resolver for server-side downloads: a name must resolve only to public addresses unless
/// an operator allowlisted it.
#[derive(Clone, Default)]
pub struct PublicResolver {
    allowed: Arc<Allowlist>,
}

/// Exact IPs and names, and `*` globs. Globs never match IP literals.
#[derive(Default)]
struct Allowlist {
    ips: BTreeSet<IpAddr>,
    names: BTreeSet<String>,
    globs: BTreeSet<String>,
}

impl PublicResolver {
    pub fn new(allowed: &[String]) -> Self {
        let mut list = Allowlist::default();
        for host in allowed {
            match literal_ip(host) {
                Some(ip) => list.ips.insert(ip),
                None if host.contains('*') => list.globs.insert(host.to_ascii_lowercase()),
                None => list.names.insert(host.to_ascii_lowercase()),
            };
        }
        Self {
            allowed: Arc::new(list),
        }
    }

    /// Refuses a literal-IP host that is not public or allowlisted; names go through `resolve`.
    pub fn ensure_literal(&self, host: &str) -> anyhow::Result<()> {
        anyhow::ensure!(
            !host.contains('%'),
            "scoped addresses are not durable destinations"
        );
        if let Some(ip) = literal_ip(host) {
            anyhow::ensure!(
                self.is_allowed_address(host, ip, is_host_address(ip)),
                "server downloads require a public destination; allowlist private hosts in outbound_private_hosts"
            );
        }
        Ok(())
    }

    /// Per-hop check for a download or redirect URL; hostnames are checked again at resolution.
    pub fn ensure_url(&self, url: &url::Url) -> anyhow::Result<()> {
        self.ensure_literal(url.host_str().unwrap_or_default())
    }

    /// Addresses a connection to `host` may use, for pinning; literals pass `ensure_literal`
    /// and a name's DNS answers pass `ensure_addresses`.
    pub async fn addresses(&self, host: &str, port: u16) -> anyhow::Result<Vec<SocketAddr>> {
        self.ensure_literal(host)?;
        if let Some(ip) = literal_ip(host) {
            return Ok(vec![SocketAddr::new(ip, port)]);
        }
        let addresses: Vec<_> = tokio::net::lookup_host((host, port))
            .await?
            .map(|address| SocketAddr::new(address.ip().to_canonical(), address.port()))
            .collect();
        self.ensure_addresses(host, &addresses)?;
        Ok(addresses)
    }

    /// Refuses the DNS answers for name `host` unless all are public or the name is allowlisted.
    /// A glob match still refuses loopback, link-local and this host's own addresses.
    pub fn ensure_addresses(&self, host: &str, addresses: &[SocketAddr]) -> anyhow::Result<()> {
        let is_allowed = addresses.iter().all(|address| {
            self.is_allowed_address(host, address.ip(), is_host_address(address.ip()))
        });
        anyhow::ensure!(
            !addresses.is_empty() && is_allowed,
            "{host} does not resolve to a public destination; allowlist it in outbound_private_hosts"
        );
        Ok(())
    }

    // Public addresses assigned to this host still need an exact name or literal-IP grant.
    fn is_allowed_address(&self, host: &str, ip: IpAddr, is_host: bool) -> bool {
        let ip = ip.to_canonical();
        let explicit = match literal_ip(host) {
            Some(literal) => literal == ip && self.allowed.ips.contains(&literal),
            None => self.is_listed_name(host),
        };
        explicit
            || (!is_host
                && (is_public_destination(ip)
                    || (self.is_glob_name(host) && is_routable_destination(ip))))
    }

    fn is_listed_name(&self, host: &str) -> bool {
        allowlist_name(host).is_some_and(|name| self.allowed.names.contains(&name))
    }

    fn is_glob_name(&self, host: &str) -> bool {
        allowlist_name(host).is_some_and(|name| {
            self.allowed
                .globs
                .iter()
                .any(|pattern| is_glob_match(pattern, &name))
        })
    }
}

impl Resolve for PublicResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let resolver = self.clone();
        Box::pin(async move {
            let addresses = resolver.addresses(name.as_str(), 0).await?;
            Ok(Box::new(addresses.into_iter()) as Addrs)
        })
    }
}

/// The canonical IP of a literal host, with or without IPv6 brackets.
fn literal_ip(host: &str) -> Option<IpAddr> {
    let ip = host.trim_matches(['[', ']']).parse::<IpAddr>().ok()?;
    Some(ip.to_canonical())
}

/// A non-IP host as allowlist entries spell it: lower case, one trailing dot removed.
fn allowlist_name(host: &str) -> Option<String> {
    let host = host.strip_suffix('.').unwrap_or(host);
    literal_ip(host)
        .is_none()
        .then(|| host.to_ascii_lowercase())
}

#[cfg(test)]
#[path = "tests/public_tests.rs"]
mod tests;
