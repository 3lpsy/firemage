use crate::{PublicResolver, transport::Target};
use firemage_outbound_types::{DelegatedHosts, DestinationDns};
use std::net::{IpAddr, SocketAddr};

/// Resolves and vets Server DNS once, or delegates a hostname without any local lookup.
pub async fn destination_targets(
    host: &str,
    port: u16,
    dns: DestinationDns,
    resolver: &PublicResolver,
    delegated_hosts: &DelegatedHosts,
) -> anyhow::Result<Vec<Target>> {
    anyhow::ensure!(port != 0, "outbound destination port must be nonzero");
    let host = host.trim_matches(['[', ']']);
    let normalized = host.trim_end_matches('.').to_ascii_lowercase();
    anyhow::ensure!(
        !host.contains('%') && !host.is_empty(),
        "invalid outbound destination host"
    );
    anyhow::ensure!(
        !matches!(
            normalized.as_str(),
            "metadata.google.internal" | "instance-data.ec2.internal" | "instance-data"
        ),
        crate::OutboundFailure::MetadataDestination
    );
    if let Ok(ip) = host.parse::<IpAddr>() {
        let ip = ip.to_canonical();
        anyhow::ensure!(
            !is_metadata_or_link_local(ip),
            crate::OutboundFailure::MetadataDestination
        );
        resolver.ensure_literal(host)?;
        return Ok(vec![Target::Address(SocketAddr::new(ip, port))]);
    }
    if dns == DestinationDns::Proxy {
        anyhow::ensure!(
            delegated_hosts.is_allowed(host),
            crate::OutboundFailure::ProxyDnsUndelegated
        );
        return Ok(vec![Target::Name(host.into(), port)]);
    }
    let addresses = resolver.addresses(host, port).await?;
    anyhow::ensure!(
        !addresses.is_empty() && addresses.len() <= 64,
        "invalid outbound DNS address count"
    );
    anyhow::ensure!(
        addresses
            .iter()
            .all(|address| !is_metadata_or_link_local(address.ip())),
        crate::OutboundFailure::MetadataDestination
    );
    Ok(addresses.into_iter().map(Target::Address).collect())
}

fn is_metadata_or_link_local(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(ip) => ip.is_link_local(),
        IpAddr::V6(ip) => {
            ip.is_unicast_link_local()
                || ip.octets() == [0xfd, 0, 0x0e, 0xc2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0x54]
        }
    }
}
