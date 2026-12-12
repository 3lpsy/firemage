use crate::{GrantOwner, GrantProxy, OwnerRef, ProxyRef, SubjectFields};
use serde::{Deserialize, Serialize};

/// Host authorization for one owner's selected proxy to resolve specific destination names.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawDelegation", into = "RawDelegation")]
pub struct OutboundDnsDelegation {
    pub owner: GrantOwner,
    pub proxy: GrantProxy,
    pub hosts: Vec<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDelegation {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    owner: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    owner_username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    proxy: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    proxy_alias: Option<String>,
    hosts: Vec<String>,
}

impl TryFrom<RawDelegation> for OutboundDnsDelegation {
    type Error = String;
    fn try_from(raw: RawDelegation) -> Result<Self, String> {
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
            hosts: raw.hosts,
        })
    }
}

impl From<OutboundDnsDelegation> for RawDelegation {
    fn from(grant: OutboundDnsDelegation) -> Self {
        let fields = SubjectFields::from_subject(grant.owner, grant.proxy);
        Self {
            owner: fields.owner,
            owner_username: fields.owner_username,
            proxy: fields.proxy,
            proxy_alias: fields.proxy_alias,
            hosts: grant.hosts,
        }
    }
}

impl OutboundDnsDelegation {
    /// Checks IDs and hosts; the config crate also checks usernames and aliases by their rules.
    pub fn validate(&self) -> anyhow::Result<()> {
        for id in [self.owner.id(), self.proxy.id()].into_iter().flatten() {
            firemage_errors::ensure_valid!(
                id.len() == 36
                    && id.bytes().enumerate().all(|(index, byte)| {
                        if [8, 13, 18, 23].contains(&index) {
                            byte == b'-'
                        } else {
                            matches!(byte, b'0'..=b'9' | b'a'..=b'f')
                        }
                    }),
                "DNS delegation requires lowercase canonical owner and proxy IDs"
            );
        }
        firemage_errors::ensure_valid!(
            !self.hosts.is_empty() && self.hosts.len() <= 128,
            "DNS delegation requires 1-128 hosts"
        );
        for pattern in &self.hosts {
            crate::hosts::ensure_pattern(pattern)?;
        }
        Ok(())
    }

    pub fn is_for(&self, owner: &OwnerRef, proxy: &ProxyRef) -> bool {
        self.owner.is_owner(owner) && self.proxy.is_proxy(proxy)
    }

    pub fn is_host_allowed(&self, host: &str) -> bool {
        crate::hosts::is_allowed(&self.hosts, host)
    }
}
