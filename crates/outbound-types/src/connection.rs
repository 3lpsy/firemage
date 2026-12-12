use crate::OutboundRoute;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DestinationDns {
    Server,
    Proxy,
}

/// An explicit route and optional resource DNS override. Legacy defaults need migration.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutboundConnection {
    pub route: OutboundRoute,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dns: Option<DestinationDns>,
}

impl OutboundConnection {
    pub fn direct() -> Self {
        Self {
            route: OutboundRoute::Direct,
            dns: None,
        }
    }

    pub fn validate(&self) -> anyhow::Result<()> {
        self.route.validate()?;
        firemage_errors::ensure_valid!(
            !self.route.is_direct() || self.dns != Some(DestinationDns::Proxy),
            "proxy DNS requires an outbound proxy"
        );
        Ok(())
    }

    /// Callers supply the selected proxy's explicit DNS setting, including migrated values.
    pub fn effective_dns(
        &self,
        proxy_default: Option<DestinationDns>,
    ) -> anyhow::Result<DestinationDns> {
        self.validate()?;
        if self.route.is_direct() {
            return Ok(DestinationDns::Server);
        }
        self.dns.or(proxy_default).ok_or_else(|| {
            firemage_errors::invalid!(
                "selected proxy has no DNS setting; migrate its destination DNS before use"
            )
        })
    }
}
