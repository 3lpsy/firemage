use crate::Runtime;
use firemage_request_signing::{DependencyKind, ResolutionStamp};

impl Runtime {
    pub(crate) async fn capture_resource_authorization(
        &self,
        owner: &str,
        proxy: Option<firemage_orm::upstream_proxies::Model>,
        stamp: &ResolutionStamp,
    ) -> anyhow::Result<firemage_queries::ResourceAuthorization> {
        let mut snapshot = firemage_queries::ResourceAuthorization {
            owner: owner.into(),
            refresh_generation: stamp
                .dependencies
                .iter()
                .find(|dependency| dependency.kind == DependencyKind::Refresh)
                .ok_or_else(|| anyhow::anyhow!("resource secret refresh dependency missing"))?
                .revision,
            expires_at: stamp.expires_at,
            is_local: self.local_resource_actor.is_some(),
            proxy,
            secrets: Vec::new(),
            providers: Vec::new(),
            proxy_dependencies: Vec::new(),
        };
        for dependency in &stamp.dependencies {
            anyhow::ensure!(
                dependency.owner == owner,
                "resource secret dependency owner mismatch"
            );
            match dependency.kind {
                DependencyKind::Secret => {
                    let row = firemage_queries::secret(&self.db, owner, &dependency.key).await?;
                    anyhow::ensure!(
                        u64::try_from(row.revision)? == dependency.revision
                            && row.incarnation == dependency.incarnation,
                        "resource secret changed during resolution"
                    );
                    snapshot.secrets.push(row);
                }
                DependencyKind::Provider => {
                    let row =
                        firemage_queries::credential_provider(&self.db, owner, &dependency.key)
                            .await?;
                    anyhow::ensure!(
                        u64::try_from(row.revision)? == dependency.revision
                            && row.id == dependency.incarnation,
                        "resource provider changed during resolution"
                    );
                    snapshot.providers.push(row);
                }
                DependencyKind::Proxy => {
                    let row =
                        firemage_queries::upstream_proxy(&self.db, owner, &dependency.key).await?;
                    anyhow::ensure!(
                        u64::try_from(row.revision)? == dependency.revision
                            && row.id == dependency.incarnation,
                        "resource dependency proxy changed during resolution"
                    );
                    // Provider route proxies also remain dependencies of catalog publication.
                    snapshot.proxy_dependencies.push(row);
                }
                DependencyKind::Refresh => {
                    anyhow::ensure!(
                        dependency.key == "cache"
                            && dependency.incarnation.is_empty()
                            && firemage_queries::secret_refresh_generation(&self.db, owner).await?
                                == dependency.revision,
                        "resource secrets refreshed during resolution"
                    );
                }
            }
        }
        Ok(snapshot)
    }
}
