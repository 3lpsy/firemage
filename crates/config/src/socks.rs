use crate::{GrantOwner, GrantProxy, OwnerRef, ProxyRef};
use firemage_outbound_types::SubjectFields;
use ipnet::IpNet;
use serde::{Deserialize, Serialize};

/// Host authorization for relay addresses distinct from one owner's SOCKS5 control peer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawRelayGrant", into = "RawRelayGrant")]
pub struct SocksUdpRelayGrant {
    pub owner: GrantOwner,
    pub proxy: GrantProxy,
    pub relays: Vec<IpNet>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRelayGrant {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    owner: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    owner_username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    proxy: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    proxy_alias: Option<String>,
    relays: Vec<IpNet>,
}

impl TryFrom<RawRelayGrant> for SocksUdpRelayGrant {
    type Error = String;
    fn try_from(raw: RawRelayGrant) -> Result<Self, String> {
        let (owner, proxy) = SubjectFields {
            owner: raw.owner,
            owner_username: raw.owner_username,
            proxy: raw.proxy,
            proxy_alias: raw.proxy_alias,
        }
        .into_subject()?;
        Ok(Self {
            owner,
            proxy,
            relays: raw.relays,
        })
    }
}

impl From<SocksUdpRelayGrant> for RawRelayGrant {
    fn from(grant: SocksUdpRelayGrant) -> Self {
        let fields = SubjectFields::from_subject(grant.owner, grant.proxy);
        Self {
            owner: fields.owner,
            owner_username: fields.owner_username,
            proxy: fields.proxy,
            proxy_alias: fields.proxy_alias,
            relays: grant.relays,
        }
    }
}

impl SocksUdpRelayGrant {
    pub fn validate(&self) -> anyhow::Result<()> {
        for id in [self.owner.id(), self.proxy.id()].into_iter().flatten() {
            firemage_wire::ensure_asset_id(id)?;
        }
        crate::grants::ensure_subject_names(&self.owner, &self.proxy)?;
        anyhow::ensure!(
            !self.relays.is_empty() && self.relays.len() <= 64,
            "SOCKS UDP relay grant requires 1-64 networks"
        );
        for network in &self.relays {
            anyhow::ensure!(
                network.addr() == network.network(),
                "SOCKS UDP relay network must be canonical"
            );
        }
        Ok(())
    }

    pub fn is_for(&self, owner: &OwnerRef, proxy: &ProxyRef) -> bool {
        self.owner.is_owner(owner) && self.proxy.is_proxy(proxy)
    }
}

pub(crate) fn parse(value: &str) -> Result<SocksUdpRelayGrant, String> {
    let grant: SocksUdpRelayGrant = toml::from_str(value).map_err(|_| {
        "SOCKS UDP relay grant requires owner or owner_username, proxy or proxy_alias, and relays TOML fields".to_owned()
    })?;
    grant.validate().map_err(|error| error.to_string())?;
    Ok(grant)
}
