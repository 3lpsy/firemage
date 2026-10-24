use super::catalog::Catalog;
use firemage_wire::{Asset, DestinationDns, OutboundConnection, OutboundRoute};

pub(super) fn asset(
    catalog: &mut Catalog,
    owner: &str,
    before: &firemage_config::Server,
    after: &mut firemage_config::Server,
    asset: &mut Asset,
) -> anyhow::Result<()> {
    let (connection, host) = match asset {
        Asset::Remote {
            url, connection, ..
        } => (connection, hostname(url)?),
        Asset::Oci {
            image, connection, ..
        } => {
            let first = image.split('/').next().unwrap_or_default();
            let host = if first.contains('.') || first.contains(':') || first == "localhost" {
                hostname(&format!("https://{first}"))?
            } else {
                "registry-1.docker.io".into()
            };
            let host = match host.as_str() {
                "docker.io" | "index.docker.io" | "registry.hub.docker.com" => {
                    "registry-1.docker.io".into()
                }
                _ => host,
            };
            (connection, host)
        }
        _ => return Ok(()),
    };
    if connection.is_none() {
        let migrated = catalog.legacy_default(owner, before, true)?;
        grant(after, owner, &migrated, &host)?;
        *connection = Some(migrated);
    }
    Ok(())
}
pub(super) fn hostname(url: &str) -> anyhow::Result<String> {
    Ok(url::Url::parse(url)?
        .host_str()
        .ok_or_else(|| anyhow::anyhow!("migration destination has no host"))?
        .trim_matches(['[', ']'])
        .trim_end_matches('.')
        .to_ascii_lowercase())
}
pub(super) fn grant(
    config: &mut firemage_config::Server,
    owner: &str,
    connection: &OutboundConnection,
    host: &str,
) -> anyhow::Result<()> {
    let OutboundRoute::Proxy { proxy } = &connection.route else {
        return Ok(());
    };
    if connection.dns != Some(DestinationDns::Proxy) || host.parse::<std::net::IpAddr>().is_ok() {
        return Ok(());
    }
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let grants = config.outbound_dns_delegations.get_or_insert_default();
    // Migration writes and dedupes UUID grants only; a name grant beside one is harmless.
    let (owner, proxy) = (
        firemage_config::GrantOwner::Id(owner.into()),
        firemage_config::GrantProxy::Id(proxy.clone()),
    );
    if grants
        .iter()
        .any(|grant| grant.owner == owner && grant.proxy == proxy && grant.is_host_allowed(&host))
    {
        return Ok(());
    }
    let grant = firemage_config::OutboundDnsDelegation {
        owner,
        proxy,
        hosts: vec![host],
    };
    grant.validate()?;
    grants.push(grant);
    Ok(())
}
