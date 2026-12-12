use crate::Runtime;
use firemage_runtime_credentials::{CredentialHost, CredentialPlatform, CredentialRuntime};
use firemage_wire::{ProviderSource, TrustConfiguration, UpstreamProxy};

impl Runtime {
    pub fn credentials(&self) -> CredentialRuntime {
        CredentialRuntime::new(
            std::sync::Arc::new(self.clone()),
            self.credential_runtime.clone(),
        )
    }
}

#[async_trait::async_trait]
impl CredentialHost for Runtime {
    fn platform(&self) -> &(dyn CredentialPlatform + 'static) {
        self
    }
    fn resource_owner_authority(
        &self,
    ) -> anyhow::Result<firemage_runtime_hardware::OwnerAuthority> {
        Runtime::resource_owner_authority(self)
    }
    async fn secrets(&self) -> anyhow::Result<&firemage_secrets::Vault> {
        Runtime::secrets(self).await
    }
    async fn resolve_catalog_proxy(
        &self,
        owner: &str,
        row: &firemage_orm::upstream_proxies::Model,
    ) -> anyhow::Result<UpstreamProxy> {
        Runtime::resolve_catalog_proxy(self, owner, row).await
    }
    async fn validate_provider_source(
        &self,
        owner: &str,
        source: &ProviderSource,
    ) -> anyhow::Result<()> {
        Runtime::validate_provider_source(self, owner, source).await
    }
    fn ensure_explicit_trust_route(&self, config: &TrustConfiguration) -> anyhow::Result<()> {
        Runtime::ensure_explicit_trust_route(self, config)
    }
}
