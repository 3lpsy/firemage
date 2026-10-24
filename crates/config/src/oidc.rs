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
            crate::OutboundRoute::Direct => anyhow::ensure!(
                self.owner.is_none(),
                "Direct OIDC does not use a credential owner"
            ),
            crate::OutboundRoute::Proxy { proxy } => {
                firemage_wire::ensure_asset_id(proxy)?;
                firemage_wire::ensure_asset_id(self.owner.as_deref().ok_or_else(|| {
                    anyhow::anyhow!("OIDC proxy requires a stable credential owner ID")
                })?)?;
            }
        }
        Ok(())
    }
}

pub(crate) fn parse(value: &str) -> Result<OidcOutbound, String> {
    let config: OidcOutbound = toml::from_str(value)
        .map_err(|_| "oidc-outbound requires owner and connection TOML fields".to_owned())?;
    config.validate().map_err(|error| error.to_string())?;
    Ok(config)
}

impl crate::Server {
    pub fn ensure_outbound_proxy_unreferenced(&self, owner: &str, id: &str) -> anyhow::Result<()> {
        let updater = self.updater();
        anyhow::ensure!(
            !(updater.outbound.owner.as_deref() == Some(owner)
                && matches!(&updater.outbound.connection.route, crate::OutboundRoute::Proxy { proxy } if proxy == id)),
            "upstream proxy is used by server updater configuration"
        );
        let referenced = self.oidc_outbound.as_ref().is_some_and(|outbound| {
            outbound.owner.as_deref() == Some(owner)
                && matches!(&outbound.connection.route, crate::OutboundRoute::Proxy { proxy } if proxy == id)
        });
        anyhow::ensure!(
            !referenced,
            "upstream proxy is used by server OIDC configuration"
        );
        for grant in self.mount_policy().metadata_profiles.values() {
            anyhow::ensure!(
                !grant.owners.iter().any(|candidate| candidate == owner)
                    || !matches!(&grant.profile.connection.route, crate::OutboundRoute::Proxy { proxy } if proxy == id),
                "upstream proxy is used by a host metadata profile"
            );
        }
        Ok(())
    }
}
