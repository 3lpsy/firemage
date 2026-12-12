use super::{catalog::Catalog, resources};
use anyhow::Context;
use firemage_wire::{
    DestinationDns, EgressPolicy, OutboundConnection, RuleAction, TunnelDestination, UpstreamRoute,
};

pub(super) fn rewrite(
    catalog: &mut Catalog,
    owner: &str,
    config: &firemage_config::Server,
    after: &mut firemage_config::Server,
    policy: &mut EgressPolicy,
) -> anyhow::Result<()> {
    for rule in policy.http.iter_mut().flat_map(|http| &mut http.rules) {
        if rule.action != RuleAction::Allow {
            continue;
        }
        let inherited = rule.connection.is_none();
        route(
            catalog,
            owner,
            config,
            &mut rule.connection,
            &mut rule.upstream,
            !rule.allowed_ips.is_empty(),
        )?;
        if inherited {
            resources::grant(after, owner, rule.connection.as_ref().context("inherited route has no connection")?,
                rule.rewrite_host.as_deref().unwrap_or(&rule.host))
                .context("legacy HTTP proxy DNS requires an exact destination or *.domain suffix; narrow the rule or explicitly select server DNS before migration")?;
        }
    }
    for tunnel in &mut policy.tunnels {
        if matches!(tunnel.destination, TunnelDestination::Unix { .. }) {
            tunnel.connection = Some(OutboundConnection::direct());
            tunnel.upstream = None;
        } else {
            let inherited = tunnel.connection.is_none();
            route(
                catalog,
                owner,
                config,
                &mut tunnel.connection,
                &mut tunnel.upstream,
                !tunnel.allowed_ips.is_empty(),
            )?;
            if inherited && let TunnelDestination::Tcp { host, .. } = &tunnel.destination {
                resources::grant(after, owner, tunnel.connection.as_ref().context("inherited tunnel has no connection")?, host)
                    .context("legacy tunnel proxy DNS requires a delegable hostname; explicitly select server DNS before migration")?;
            }
        }
    }
    policy.validate()?;
    policy.ensure_no_inline_upstreams()
}
fn route(
    catalog: &mut Catalog,
    owner: &str,
    config: &firemage_config::Server,
    connection: &mut Option<OutboundConnection>,
    legacy: &mut Option<UpstreamRoute>,
    cidrs: bool,
) -> anyhow::Result<()> {
    if let Some(connection) = connection {
        anyhow::ensure!(
            legacy.is_none(),
            "ambiguous legacy and explicit policy route"
        );
        connection.validate()?;
        return Ok(());
    }
    let mut result = match legacy.take() {
        None | Some(UpstreamRoute::Default) => catalog.legacy_default(owner, config, false)?,
        Some(UpstreamRoute::Direct) => OutboundConnection::direct(),
        Some(UpstreamRoute::Proxy { proxy }) => catalog.connection(owner, proxy)?,
        Some(UpstreamRoute::Inline { proxy }) => {
            let id = catalog.intern(owner, &proxy)?;
            catalog.connection(owner, id)?
        }
    };
    if cidrs {
        result.dns = Some(DestinationDns::Server);
    }
    *connection = Some(result);
    Ok(())
}
