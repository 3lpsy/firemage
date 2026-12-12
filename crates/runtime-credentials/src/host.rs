use firemage_orm::upstream_proxies;
use firemage_outbound::RoutedClient;
use firemage_runtime_file_assets::FileAssetsHost;
use firemage_runtime_hardware::OwnerAuthority;
use firemage_runtime_host::{Egress, Guests};
use firemage_wire::{OutboundConnection, ProviderSource, TrustConfiguration, UpstreamProxy};
use std::sync::Arc;

pub trait CredentialPlatform: FileAssetsHost + Guests + Egress {}
impl<T: FileAssetsHost + Guests + Egress> CredentialPlatform for T {}

#[async_trait::async_trait]
pub trait CredentialHost: Send + Sync {
    fn platform(&self) -> &(dyn CredentialPlatform + 'static);
    fn resource_owner_authority(&self) -> anyhow::Result<OwnerAuthority>;
    async fn ensure_resource_owner(&self, owner: &str) -> anyhow::Result<()> {
        self.resource_owner_authority()?.ensure(owner).await
    }
    async fn secrets(&self) -> anyhow::Result<&firemage_secrets::Vault>;
    async fn resource_client(
        &self,
        owner: &str,
        connection: &OutboundConnection,
        destination_ca: Option<String>,
        names: &[String],
    ) -> anyhow::Result<RoutedClient> {
        Ok(self
            .platform()
            .resource_client_captured(owner, connection, destination_ca, None, names)
            .await?
            .0)
    }
    async fn resolve_catalog_proxy(
        &self,
        owner: &str,
        row: &upstream_proxies::Model,
    ) -> anyhow::Result<UpstreamProxy>;
    async fn validate_provider_source(
        &self,
        owner: &str,
        source: &ProviderSource,
    ) -> anyhow::Result<()>;
    fn ensure_explicit_trust_route(&self, config: &TrustConfiguration) -> anyhow::Result<()>;
}

#[derive(Clone)]
pub struct CredentialRuntime {
    pub(crate) host: Arc<dyn CredentialHost>,
    pub(crate) credential_runtime: crate::CredentialState,
}

impl CredentialRuntime {
    pub fn new(host: Arc<dyn CredentialHost>, state: crate::CredentialState) -> Self {
        Self {
            host,
            credential_runtime: state,
        }
    }
    pub(crate) fn db(&self) -> &firemage_queries::DatabaseConnection {
        self.host.platform().db()
    }
    pub(crate) fn config(&self) -> &firemage_config::Server {
        self.host.platform().config()
    }
    pub(crate) async fn lock(&self, name: &str) -> tokio::sync::OwnedMutexGuard<()> {
        self.host.platform().lock(name).await
    }
    pub(crate) fn assets(&self) -> firemage_runtime_file_assets::FileAssets<'_> {
        firemage_runtime_file_assets::FileAssets::new(self.host.platform())
    }
    /// Connectors retain only the authority, database and worker state, outside the egress manager's ownership graph.
    pub fn tls_connector(
        &self,
    ) -> anyhow::Result<Arc<dyn firemage_egress_proxy::ClientIdentityConnector>> {
        Ok(Arc::new(crate::credential_runtime::Connector {
            db: self.db().clone(),
            authority: self.host.resource_owner_authority()?,
            state: self.credential_runtime.clone(),
        }))
    }
}
