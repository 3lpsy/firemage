use crate::Runtime;
use anyhow::Context;
use firemage_config::{DestinationDns, OidcOutbound, OutboundRoute};
use firemage_outbound::ClientPolicy;
use firemage_request_signing::{ResolutionStamp, SecretResolver};
use std::time::Duration;

/// One login's owner-scoped dependencies. Rechecked before and after every issuer request.
pub struct OidcConnection {
    runtime: Runtime,
    dns: DestinationDns,
    proxy: Option<firemage_orm::upstream_proxies::Model>,
    secrets: Vec<firemage_orm::secrets::Model>,
    stamps: tokio::sync::Mutex<Vec<ResolutionStamp>>,
}

impl Runtime {
    /// Fences preflight snapshots against concurrent catalog writers for a synchronous config save.
    pub async fn fence_oidc_connections(
        &self,
        connections: &[OidcConnection],
    ) -> anyhow::Result<Option<firemage_queries::OutboundDependencyFence>> {
        let dependencies: Vec<_> = connections
            .iter()
            .filter_map(|connection| {
                connection
                    .proxy
                    .as_ref()
                    .map(|proxy| firemage_queries::OutboundDependencies {
                        proxy: proxy.clone(),
                        secrets: connection.secrets.clone(),
                    })
            })
            .collect();
        if dependencies.is_empty() {
            return Ok(None);
        }
        Ok(Some(
            firemage_queries::fence_outbound_dependencies(&self.db, &dependencies).await?,
        ))
    }

    pub async fn oidc_connection(&self, config: &OidcOutbound) -> anyhow::Result<OidcConnection> {
        config.validate()?;
        let mut connection = OidcConnection {
            runtime: self.clone(),
            dns: DestinationDns::Server,
            proxy: None,
            secrets: Vec::new(),
            stamps: tokio::sync::Mutex::new(Vec::new()),
        };
        if let OutboundRoute::Proxy { proxy } = &config.connection.route {
            let owner = config
                .owner
                .as_deref()
                .context("proxied OIDC connection requires a credential owner")?;
            anyhow::ensure!(
                !firemage_queries::user(&self.db, owner).await?.disabled,
                "OIDC credential owner is disabled"
            );
            let row = firemage_queries::upstream_proxy(&self.db, owner, proxy).await?;
            let definition: firemage_wire::UpstreamProxy = serde_json::from_str(&row.spec)?;
            let mut names: Vec<_> = definition
                .username
                .iter()
                .chain(definition.password.iter())
                .filter_map(|value| value.secret_name())
                .chain(row.ca_secret.as_deref())
                .collect();
            names.sort_unstable();
            names.dedup();
            for name in names {
                connection
                    .secrets
                    .push(firemage_queries::secret(&self.db, owner, name).await?);
            }
            definition.validate()?;
            if let Some(pem) = &definition.ca_pem {
                firemage_outbound::transport::validate_ca_pem(pem)?;
            }
            connection.proxy = Some(row);
        }
        let proxy_dns = connection
            .proxy
            .as_ref()
            .map(|row| {
                serde_json::from_str::<firemage_wire::UpstreamProxy>(&row.spec)
                    .map(|proxy| proxy.dns)
            })
            .transpose()?;
        connection.dns = config.connection.effective_dns(proxy_dns)?;
        connection.ensure_authorized().await?;
        Ok(connection)
    }
}

impl OidcConnection {
    pub async fn ensure_authorized(&self) -> anyhow::Result<()> {
        if let Some(expected) = &self.proxy {
            let owner = &expected.owner_id;
            anyhow::ensure!(
                !firemage_queries::user(&self.runtime.db, owner)
                    .await?
                    .disabled,
                "OIDC credential owner is disabled"
            );
            let current =
                firemage_queries::upstream_proxy(&self.runtime.db, owner, &expected.id).await?;
            firemage_errors::ensure_state!(
                current == *expected,
                "OIDC proxy changed during login; retry"
            );
            for stamp in self.stamps.lock().await.iter() {
                self.runtime
                    .secrets()
                    .await?
                    .ensure_current(owner, stamp)
                    .await?;
            }
            for expected in &self.secrets {
                let current =
                    firemage_queries::secret(&self.runtime.db, owner, &expected.name).await?;
                firemage_errors::ensure_state!(
                    current == *expected,
                    "OIDC credential changed during login; retry"
                );
            }
        }
        Ok(())
    }

    pub async fn send(
        &self,
        request: reqwest::Request,
        destination_ca: Option<&str>,
    ) -> anyhow::Result<reqwest::Response> {
        tokio::time::timeout(
            Duration::from_secs(15),
            self.send_inner(request, destination_ca),
        )
        .await
        .map_err(|_| firemage_errors::upstream!("OIDC request timed out"))?
    }

    async fn send_inner(
        &self,
        request: reqwest::Request,
        destination_ca: Option<&str>,
    ) -> anyhow::Result<reqwest::Response> {
        self.ensure_authorized().await?;
        let url = request.url();
        let host = url
            .host_str()
            .ok_or_else(|| anyhow::anyhow!("OIDC host missing"))?;
        let port = url
            .port_or_known_default()
            .ok_or_else(|| anyhow::anyhow!("OIDC port missing"))?;
        let resolver = firemage_outbound::PublicResolver::new(
            self.runtime
                .config
                .outbound_private_hosts
                .as_deref()
                .unwrap_or_default(),
        );
        let delegated_hosts = match &self.proxy {
            Some(row) => self.runtime.delegated_hosts(row).await?,
            None => Default::default(),
        };
        let targets = firemage_outbound::destination_targets(
            host,
            port,
            self.dns,
            &resolver,
            &delegated_hosts,
        )
        .await?;
        let target = targets
            .first()
            .ok_or_else(|| firemage_errors::upstream!("OIDC destination has no addresses"))?;
        let mut policy = ClientPolicy {
            timeout: Duration::from_secs(15),
            ..Default::default()
        };
        let response = if let Some(row) = &self.proxy {
            let scoped = self.runtime.secrets().await?.scoped(row.owner_id.clone());
            let names = self
                .secrets
                .iter()
                .map(|row| row.name.clone())
                .collect::<Vec<_>>();
            let batch = scoped.resolve_batch(&names).await?;
            let mut proxy: firemage_wire::UpstreamProxy = serde_json::from_str(&row.spec)?;
            if let Some(name) = &row.ca_secret {
                proxy.ca_pem = Some(batch.value(name)?.to_owned());
            }
            proxy.validate()?;
            policy.proxy = Some(proxy);
            policy.require_proxy = true;
            self.ensure_authorized().await?;
            scoped.ensure_current(&batch.stamp).await?;
            let pending = firemage_outbound::send_target(
                request,
                target,
                &policy,
                &batch,
                destination_ca,
                131072,
            );
            tokio::pin!(pending);
            let mut checks = tokio::time::interval(Duration::from_millis(500));
            let response = loop {
                tokio::select! {
                    result = &mut pending => break result?,
                    _ = checks.tick() => {
                        self.ensure_authorized().await?;
                        scoped.ensure_current(&batch.stamp).await?;
                    }
                }
            };
            scoped.ensure_current(&batch.stamp).await?;
            let mut stamps = self.stamps.lock().await;
            anyhow::ensure!(stamps.len() < 128, "OIDC login exceeded its request limit");
            stamps.push(batch.stamp.clone());
            response
        } else {
            firemage_outbound::send_target(
                request,
                target,
                &policy,
                &firemage_outbound::NoSecrets,
                destination_ca,
                131072,
            )
            .await?
        };
        self.ensure_authorized().await?;
        Ok(response)
    }
}
