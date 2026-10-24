use crate::transport::Target;
use anyhow::{Result, ensure};
use firemage_outbound::{is_host_address, is_public_destination, is_routable_destination};
use ipnet::IpNet;
use std::net::{IpAddr, SocketAddr};

/// Addresses a destination may resolve to when its rule names no `allowed_ips`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Scope {
    /// Public unicast only (HTTP rules).
    Public,
    /// Public or private networks, never loopback, link-local or the host itself (tunnels).
    Routable,
}

impl Scope {
    pub fn is_allowed(self, ip: IpAddr) -> bool {
        let ip = ip.to_canonical();
        let in_scope = match self {
            Self::Public => is_public_destination(ip),
            Self::Routable => is_routable_destination(ip),
        };
        in_scope && !is_host_address(ip)
    }
}

/// Server DNS pins approved addresses; proxy DNS requires a host-owned name delegation.
/// Explicit CIDR constraints cannot be proven when a proxy resolves the hostname.
pub(crate) async fn target(
    host: &str,
    port: u16,
    allowed: &[IpNet],
    scope: Scope,
    upstream: Option<&firemage_egress_policy::UpstreamProxy>,
) -> Result<Target> {
    ensure!(
        !host.contains('%'),
        "scoped addresses are not durable destinations"
    );
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
    if let Some(proxy) = upstream
        && proxy.dns == firemage_egress_policy::DestinationDns::Proxy
    {
        ensure!(
            allowed.is_empty(),
            "proxy DNS is incompatible with allowed_ips; select server DNS"
        );
        ensure_upstream_name(host, scope)?;
        if let Ok(address) = host.parse::<IpAddr>() {
            return Ok(Target::addresses(
                vec![SocketAddr::new(address.to_canonical(), port)],
                deadline,
            ));
        }
        ensure!(
            proxy.delegated_dns_hosts.is_allowed(host),
            "proxy DNS requires host-authorized destination delegation; select server DNS"
        );
        return Ok(Target::name(
            firemage_network_types::canonical_host(host),
            port,
            deadline,
        ));
    }
    Ok(Target::addresses(
        destination(host, port, allowed, scope, deadline).await?,
        deadline,
    ))
}

/// Checks what the host can see of a name it hands to an upstream: IP literals and `localhost`.
fn ensure_upstream_name(host: &str, scope: Scope) -> Result<()> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        ensure!(scope.is_allowed(ip), "destination address is not allowed");
    }
    let name = host.trim_end_matches('.').to_ascii_lowercase();
    ensure!(
        name != "localhost"
            && !name.ends_with(".localhost")
            && !matches!(
                name.as_str(),
                "metadata.google.internal" | "instance-data" | "instance-data.ec2.internal"
            ),
        "destination address is not allowed"
    );
    Ok(())
}

pub(crate) async fn destination(
    host: &str,
    port: u16,
    allowed: &[IpNet],
    scope: Scope,
    deadline: tokio::time::Instant,
) -> Result<Vec<SocketAddr>> {
    let addresses =
        tokio::time::timeout_at(deadline, tokio::net::lookup_host((host, port))).await??;
    let allowed = allowed
        .iter()
        .copied()
        .map(firemage_network_types::canonical_net)
        .collect::<Result<Vec<_>>>()?;
    let mut approved = Vec::new();
    for address in addresses {
        let ip = address.ip().to_canonical();
        if matches!(address, SocketAddr::V6(address) if address.scope_id() != 0) {
            continue;
        }
        let address = SocketAddr::new(ip, address.port());
        let is_allowed = if allowed.is_empty() {
            scope.is_allowed(ip)
        } else {
            allowed.iter().any(|net| net.contains(&ip))
        };
        if is_allowed && !approved.contains(&address) {
            approved.push(address);
        }
    }
    ensure!(
        !approved.is_empty(),
        "destination has no policy-approved IP address"
    );
    ensure!(
        approved.len() <= 64,
        "destination resolved too many addresses"
    );
    Ok(approved)
}
