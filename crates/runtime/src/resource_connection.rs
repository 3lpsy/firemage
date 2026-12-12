use crate::Runtime;
use firemage_outbound::{ClientPolicy, ConnectionAuthorizer, RoutedClient};
use firemage_request_signing::{ResolutionStamp, ResolvedSecrets, SecretResolver};
use firemage_wire::{OutboundConnection, OutboundRoute};
use std::{sync::Arc, time::Duration};

/// Captured credential authority for a resource operation, checked until its body is consumed.
struct Authorization {
    runtime: Runtime,
    owner: String,
    proxy: Option<firemage_orm::upstream_proxies::Model>,
    resolver: Arc<firemage_secrets::ScopedSecrets>,
    stamp: Option<ResolutionStamp>,
}

#[async_trait::async_trait]
impl ConnectionAuthorizer for Authorization {
    async fn ensure_authorized(&self) -> anyhow::Result<()> {
        self.runtime.ensure_resource_owner(&self.owner).await?;
        if let Some(expected) = &self.proxy {
            let current =
                firemage_queries::upstream_proxy(&self.runtime.db, &self.owner, &expected.id)
                    .await?;
            firemage_errors::ensure_state!(
                current == *expected,
                "resource proxy changed during transfer"
            );
        }
        if let Some(stamp) = &self.stamp {
            self.resolver.ensure_current(stamp).await?;
        }
        Ok(())
    }
}

impl Runtime {
    /// Local resource authority uses the engine's verified, retained data-directory lock.
    #[doc(hidden)]
    pub async fn authorize_locked_resource_owner(
        &mut self,
        owner: &str,
        lock: &Arc<firemage_runtime_host::DataDirectoryLock>,
    ) -> anyhow::Result<()> {
        self.local_resource_actor = Some(
            self.hardware()
                .hardware_actor_for_locked_engine(owner, lock)
                .await?,
        );
        // A read-only clone may have opened the store before the engine gained local authority.
        let vault = self
            .secrets
            .get()
            .cloned()
            .map(|vault| vault.with_direct_owner());
        self.secrets =
            Arc::new(vault.map_or_else(tokio::sync::OnceCell::new, tokio::sync::OnceCell::from));
        Ok(())
    }

    pub(crate) async fn ensure_resource_owner(&self, owner: &str) -> anyhow::Result<()> {
        self.resource_owner_authority()?.ensure(owner).await
    }

    /// Resolves an explicit owner-scoped resource route without reading global route defaults.
    pub(crate) async fn resource_client(
        &self,
        owner: &str,
        connection: &OutboundConnection,
        destination_ca: Option<String>,
        secret_names: &[String],
    ) -> anyhow::Result<RoutedClient> {
        Ok(self
            .resource_client_captured(owner, connection, destination_ca, None, secret_names)
            .await?
            .0)
    }

    pub(crate) async fn resource_client_captured(
        &self,
        owner: &str,
        connection: &OutboundConnection,
        destination_ca: Option<String>,
        destination_ca_name: Option<&str>,
        secret_names: &[String],
    ) -> anyhow::Result<(
        RoutedClient,
        ResolvedSecrets,
        firemage_queries::ResourceAuthorization,
    )> {
        connection.validate()?;
        firemage_wire::ensure_asset_id(owner)?;
        self.ensure_resource_owner(owner).await?;
        let resolver = Arc::new(self.secrets().await?.scoped(owner.into()));
        let mut authorization = Authorization {
            runtime: self.clone(),
            owner: owner.into(),
            proxy: None,
            resolver: resolver.clone(),
            stamp: None,
        };
        let mut names = secret_names.to_vec();
        let mut proxy = match &connection.route {
            OutboundRoute::Direct => None,
            OutboundRoute::Proxy { proxy } => {
                // Stored resources contain canonical IDs; aliases are resolved on import.
                firemage_wire::ensure_asset_id(proxy)?;
                let row = firemage_queries::upstream_proxy(&self.db, owner, proxy).await?;
                let proxy: firemage_wire::UpstreamProxy = serde_json::from_str(&row.spec)?;
                names.extend(
                    proxy
                        .username
                        .iter()
                        .chain(proxy.password.iter())
                        .filter_map(|source| source.secret_name().map(str::to_owned)),
                );
                names.extend(row.ca_secret.clone());
                authorization.proxy = Some(row);
                Some(proxy)
            }
        };
        names.sort_unstable();
        names.dedup();
        names.extend(destination_ca_name.map(str::to_owned));
        let captured = resolver.resolve_batch(&names).await?;
        authorization.stamp = Some(captured.stamp.clone());
        if let Some(proxy) = &mut proxy {
            if let Some(name) = authorization
                .proxy
                .as_ref()
                .and_then(|row| row.ca_secret.as_deref())
            {
                proxy.ca_pem = Some(captured.value(name)?.to_owned());
            }
            proxy.validate()?;
        }
        let destination_ca = match destination_ca_name {
            Some(name) => Some(captured.value(name)?.to_owned()),
            None => destination_ca,
        };
        let dns = connection.effective_dns(proxy.as_ref().map(|proxy| proxy.dns))?;
        let delegated_hosts = match &authorization.proxy {
            Some(row) => self.delegated_hosts(row).await?,
            None => Default::default(),
        };
        let publication = self
            .capture_resource_authorization(owner, authorization.proxy.clone(), &captured.stamp)
            .await?;
        authorization.ensure_authorized().await?;
        use sha2::{Digest, Sha256};
        let mut scope = Sha256::new();
        scope.update(owner.as_bytes());
        scope.update(serde_json::to_vec(connection)?);
        if let Some(proxy) = &authorization.proxy {
            scope.update(proxy.spec.as_bytes());
            scope.update(proxy.revision.to_le_bytes());
        }
        scope.update(format!("{:?}", captured.stamp.dependencies));
        for (name, value) in &captured.values {
            scope.update(name.as_bytes());
            scope.update(Sha256::digest(value.expose().as_bytes()));
        }
        let cache_scope = format!("{:x}", scope.finalize());
        let policy = ClientPolicy {
            require_proxy: proxy.is_some(),
            proxy,
            timeout: Duration::from_secs(600),
            ..Default::default()
        };
        let mut client = RoutedClient::new(
            policy,
            dns,
            self.private_hosts_resolver(),
            delegated_hosts,
            Arc::new(captured.clone()),
            Arc::new(authorization),
            destination_ca,
        )?
        .with_cache_scope(cache_scope);
        if let Some(expires_at) = captured.stamp.expires_at {
            client = client.with_deadline(tokio::time::Instant::from_std(expires_at));
        }
        Ok((client, captured, publication))
    }
}

#[cfg(test)]
mod tests;
