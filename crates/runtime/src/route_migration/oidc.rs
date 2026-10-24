use super::{catalog::Catalog, resources};
use firemage_config::{OidcOutbound, OutboundConnection, Server};

pub(super) fn rewrite(
    catalog: &mut Catalog,
    before: &Server,
    after: &mut Server,
) -> anyhow::Result<()> {
    if after.oidc_outbound.is_some() {
        return Ok(());
    }
    let selected = if before.oidc_issuer.is_some() && before.egress_upstream.is_some() {
        let owner = before.outbound_proxy_owner.as_deref().ok_or_else(|| {
            anyhow::anyhow!(
                "legacy OIDC uses the global proxy; supply --outbound-proxy-owner for migration or configure an explicit OIDC connection"
            )
        })?;
        let connection = catalog.legacy_default(owner, before, true)?;
        resources::grant(
            after,
            owner,
            &connection,
            &resources::hostname(before.oidc_issuer.as_deref().unwrap())?,
        )?;
        OidcOutbound {
            connection,
            owner: Some(owner.into()),
        }
    } else {
        OidcOutbound {
            connection: OutboundConnection::direct(),
            owner: None,
        }
    };
    selected.validate()?;
    after.oidc_outbound = Some(selected);
    Ok(())
}
