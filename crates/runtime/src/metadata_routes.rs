use crate::Runtime;
use firemage_request_signing::{DependencyKind, DependencyRevision, ResolutionStamp};
use std::{collections::BTreeMap, sync::Arc};

struct MetadataRoutes {
    runtime: Runtime,
    owner: String,
}
impl Runtime {
    pub(crate) fn credentials_resolver(
        &self,
        owner: &str,
    ) -> anyhow::Result<firemage_credentials::Resolver> {
        let profiles = self
            .config
            .mount_policy()
            .metadata_profiles
            .into_iter()
            .filter(|(_, grant)| grant.owners.iter().any(|id| id == owner))
            .map(|(name, grant)| (name, grant.profile))
            .collect::<BTreeMap<_, _>>();
        Ok(
            firemage_credentials::Resolver::new(profiles)?.with_metadata_routes(Arc::new(
                MetadataRoutes {
                    runtime: self.clone(),
                    owner: owner.into(),
                },
            )),
        )
    }
}
#[async_trait::async_trait]
impl firemage_credentials::MetadataRouteResolver for MetadataRoutes {
    async fn resolve(
        &self,
        profile: &firemage_credentials::MetadataProfile,
    ) -> anyhow::Result<firemage_credentials::MetadataRoute> {
        profile
            .ensure_valid()
            .map_err(|error| firemage_errors::invalid!("{error}"))?;
        let firemage_wire::OutboundRoute::Proxy { proxy } = &profile.connection.route else {
            return Err(firemage_errors::invalid!(
                "metadata route adapter requires an explicit proxy"
            ));
        };
        let row = firemage_queries::upstream_proxy(&self.runtime.db, &self.owner, proxy).await?;
        let mut resolved = self
            .runtime
            .resolve_catalog_proxy(&self.owner, &row)
            .await?;
        resolved.dns = profile.connection.effective_dns(Some(resolved.dns))?;
        Ok(firemage_credentials::MetadataRoute {
            policy: firemage_outbound::ClientPolicy {
                proxy: Some(resolved),
                require_proxy: true,
                ..Default::default()
            },
            stamp: ResolutionStamp {
                is_cacheable: true,
                expires_at: None,
                dependencies: vec![DependencyRevision {
                    owner: self.owner.clone(),
                    kind: DependencyKind::Proxy,
                    key: row.id.clone(),
                    revision: u64::try_from(row.revision)?,
                    incarnation: row.id,
                }],
            },
        })
    }
}

#[cfg(test)]
mod tests;
