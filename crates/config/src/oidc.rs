use serde::{Deserialize, Serialize};

/// Host-selected route and stable account ID that owns its proxy credentials.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OidcOutbound {
    pub connection: crate::OutboundConnection,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
}

impl OidcOutbound {
    pub fn validate(&self) -> anyhow::Result<()> {
        self.connection.validate()?;
        match &self.connection.route {
            crate::OutboundRoute::Direct => firemage_errors::ensure_valid!(
                self.owner.is_none(),
                "Direct OIDC does not use a credential owner"
            ),
            crate::OutboundRoute::Proxy { proxy } => {
                firemage_wire::ensure_asset_id(proxy)?;
                firemage_wire::ensure_asset_id(self.owner.as_deref().ok_or_else(|| {
                    firemage_errors::invalid!("OIDC proxy requires a stable credential owner ID")
                })?)?;
            }
        }
        Ok(())
    }
}

impl crate::Server {
    pub fn ensure_outbound_proxy_unreferenced(&self, owner: &str, id: &str) -> anyhow::Result<()> {
        let updater = self.updater();
        firemage_errors::ensure_state!(
            !(updater.outbound.owner.as_deref() == Some(owner)
                && matches!(&updater.outbound.connection.route, crate::OutboundRoute::Proxy { proxy } if proxy == id)),
            "upstream proxy is used by server updater configuration"
        );
        let referenced = self.oidc_outbound.as_ref().is_some_and(|outbound| {
            outbound.owner.as_deref() == Some(owner)
                && matches!(&outbound.connection.route, crate::OutboundRoute::Proxy { proxy } if proxy == id)
        });
        firemage_errors::ensure_state!(
            !referenced,
            "upstream proxy is used by server OIDC configuration"
        );
        for grant in self.mount_policy().metadata_profiles.values() {
            firemage_errors::ensure_state!(
                !grant.owners.iter().any(|candidate| candidate == owner)
                    || !matches!(&grant.profile.connection.route, crate::OutboundRoute::Proxy { proxy } if proxy == id),
                "upstream proxy is used by a host metadata profile"
            );
        }
        Ok(())
    }
}
