use firemage_queries::RouteMigrationProxy;
use firemage_wire::{OutboundConnection, OutboundRoute, UpstreamProxy, UpstreamProxyInput};

pub(super) struct Catalog {
    pub existing: Vec<firemage_orm::upstream_proxies::Model>,
    pub planned: Vec<RouteMigrationProxy>,
}
impl Catalog {
    /// Reuse an owner's identical definition; credentials never cross an owner boundary.
    pub fn intern(&mut self, owner: &str, proxy: &UpstreamProxy) -> anyhow::Result<String> {
        proxy.validate()?;
        for row in &self.existing {
            if row.owner_id == owner
                && row.ca_secret.is_none()
                && serde_json::from_str::<UpstreamProxy>(&row.spec)? == *proxy
            {
                return Ok(row.id.clone());
            }
        }
        if let Some(row) = self
            .planned
            .iter()
            .find(|row| row.owner == owner && row.input.proxy == *proxy)
        {
            return Ok(row.id.clone());
        }
        let id = uuid::Uuid::new_v4().to_string();
        self.planned.push(RouteMigrationProxy {
            id: id.clone(),
            owner: owner.into(),
            input: UpstreamProxyInput {
                alias: format!("migrated-{id}"),
                proxy: proxy.clone(),
                ca_secret: None,
            },
        });
        Ok(id)
    }
    pub fn proxy(&self, owner: &str, id: &str) -> anyhow::Result<UpstreamProxy> {
        if let Some(row) = self
            .planned
            .iter()
            .find(|row| row.owner == owner && row.id == id)
        {
            return Ok(row.input.proxy.clone());
        }
        let row = self
            .existing
            .iter()
            .find(|row| row.owner_id == owner && row.id == id)
            .ok_or_else(|| {
                firemage_errors::invalid!(
                    "migration proxy reference is not owned by resource owner"
                )
            })?;
        Ok(serde_json::from_str(&row.spec)?)
    }
    pub fn connection(&self, owner: &str, id: String) -> anyhow::Result<OutboundConnection> {
        let dns = self.proxy(owner, &id)?.dns;
        Ok(OutboundConnection {
            route: OutboundRoute::Proxy { proxy: id },
            dns: Some(dns),
        })
    }
    pub fn legacy_default(
        &mut self,
        owner: &str,
        config: &firemage_config::Server,
        host_credentials: bool,
    ) -> anyhow::Result<OutboundConnection> {
        let Some(proxy) = &config.egress_upstream else {
            return Ok(OutboundConnection::direct());
        };
        if host_credentials
            && proxy
                .username
                .iter()
                .chain(proxy.password.iter())
                .any(|source| source.secret_name().is_some())
        {
            anyhow::ensure!(
                config.outbound_proxy_owner.as_deref() == Some(owner),
                "legacy resource proxy credentials belong to another owner; assign an explicit owned proxy before migration"
            );
        }
        let id = self.intern(owner, proxy)?;
        self.connection(owner, id)
    }
}
