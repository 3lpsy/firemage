use crate::Runtime;
use firemage_orm::{egress_policies, upstream_proxies, vms};
use firemage_wire::{
    CatalogEgressPolicy, CatalogUpstreamProxy, EgressPolicyInput, EgressPolicyReference,
    EgressVmReference, UpstreamProxyInput,
};

fn vm(row: vms::Model) -> EgressVmReference {
    EgressVmReference {
        id: row.id,
        owner_id: row.owner_id,
        name: row.name,
        state: row.state,
        error: row.error,
    }
}

/// Catalog views with their VM and policy references. `None` owner = every owner (admin).
impl Runtime {
    pub async fn policy_row(
        &self,
        owner: Option<&str>,
        id: &str,
    ) -> anyhow::Result<egress_policies::Model> {
        match owner {
            Some(owner) => firemage_queries::egress_policy(&self.db, owner, id).await,
            None => firemage_queries::egress_policy_by_id(&self.db, id).await,
        }
    }
    pub async fn proxy_row(
        &self,
        owner: Option<&str>,
        id: &str,
    ) -> anyhow::Result<upstream_proxies::Model> {
        match owner {
            Some(owner) => firemage_queries::upstream_proxy(&self.db, owner, id).await,
            None => firemage_queries::upstream_proxy_by_id(&self.db, id).await,
        }
    }
    pub async fn catalog_policies(
        &self,
        owner: Option<&str>,
    ) -> anyhow::Result<Vec<CatalogEgressPolicy>> {
        let rows = firemage_queries::egress_policies(&self.db, owner).await?;
        let mut result = Vec::with_capacity(rows.len());
        for row in rows {
            result.push(self.policy_view(row).await?);
        }
        Ok(result)
    }
    pub async fn catalog_policy(
        &self,
        owner: Option<&str>,
        id: &str,
    ) -> anyhow::Result<CatalogEgressPolicy> {
        self.policy_view(self.policy_row(owner, id).await?).await
    }
    pub async fn catalog_proxies(
        &self,
        owner: Option<&str>,
    ) -> anyhow::Result<Vec<CatalogUpstreamProxy>> {
        let rows = firemage_queries::upstream_proxies(&self.db, owner).await?;
        let mut result = Vec::with_capacity(rows.len());
        for row in rows {
            result.push(self.proxy_view(row).await?);
        }
        Ok(result)
    }
    pub async fn catalog_proxy(
        &self,
        owner: Option<&str>,
        id: &str,
    ) -> anyhow::Result<CatalogUpstreamProxy> {
        self.proxy_view(self.proxy_row(owner, id).await?).await
    }
    pub async fn policy_view(
        &self,
        row: egress_policies::Model,
    ) -> anyhow::Result<CatalogEgressPolicy> {
        let vms: Vec<_> = firemage_queries::policy_vms(&self.db, &row.owner_id, &row.id)
            .await?
            .into_iter()
            .map(vm)
            .collect();
        Ok(CatalogEgressPolicy {
            id: row.id,
            owner_id: row.owner_id,
            revision: u64::try_from(row.revision)?,
            input: EgressPolicyInput {
                alias: row.alias,
                policy: serde_json::from_str(&row.spec)?,
            },
            vm_count: vms.len(),
            vms,
        })
    }
    pub async fn proxy_view(
        &self,
        row: upstream_proxies::Model,
    ) -> anyhow::Result<CatalogUpstreamProxy> {
        let policies: Vec<_> = firemage_queries::proxy_policies(&self.db, &row.owner_id, &row.id)
            .await?
            .into_iter()
            .map(|p| EgressPolicyReference {
                id: p.id,
                alias: p.alias,
            })
            .collect();
        let mut vm_rows = firemage_queries::proxy_vms(&self.db, &row.owner_id, &row.id).await?;
        for resource in
            firemage_queries::proxy_resource_vms(&self.db, &row.owner_id, &row.id).await?
        {
            if !vm_rows.iter().any(|row| row.id == resource.id) {
                vm_rows.push(resource);
            }
        }
        let vms: Vec<_> = vm_rows.into_iter().map(vm).collect();
        let server_trusts: Vec<_> =
            firemage_queries::proxy_server_trusts(&self.db, &row.owner_id, &row.id)
                .await?
                .into_iter()
                .map(|trust| EgressPolicyReference {
                    id: trust.id,
                    alias: trust.alias,
                })
                .collect();
        let proxy: firemage_wire::UpstreamProxy = serde_json::from_str(&row.spec)?;
        let udp_capability = match self.egress.get() {
            Some(manager) => manager.socks_udp_capability(&row.id, &proxy),
            None => firemage_wire::UdpCapability {
                state: if proxy.udp.is_some() {
                    firemage_wire::UdpCapabilityState::NotChecked
                } else {
                    firemage_wire::UdpCapabilityState::Disabled
                },
                checked_at_ms: None,
            },
        };
        Ok(CatalogUpstreamProxy {
            udp_capability,
            id: row.id,
            owner_id: row.owner_id,
            revision: u64::try_from(row.revision)?,
            input: UpstreamProxyInput {
                alias: row.alias,
                proxy: serde_json::from_str(&row.spec)?,
                ca_secret: row.ca_secret,
            },
            vm_count: vms.len(),
            vms,
            server_trust_count: server_trusts.len(),
            server_trusts,
            policy_count: policies.len(),
            policies,
        })
    }
}
