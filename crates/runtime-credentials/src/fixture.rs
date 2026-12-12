use crate::{CredentialHost, CredentialPlatform, CredentialRuntime, CredentialState};
use firemage_runtime_hardware::{Hardware, HardwareActor, HardwareBroker, OwnerAuthority};
use firemage_runtime_test_support::TestHost;
use firemage_wire::{ProviderSource, TrustConfiguration, UpstreamProxy, VmSpec};
use std::sync::Arc;

#[derive(Clone)]
struct Host {
    platform: TestHost,
    hardware: Hardware,
    local: Option<HardwareActor>,
    vault: Arc<tokio::sync::OnceCell<firemage_secrets::Vault>>,
}

#[async_trait::async_trait]
impl CredentialHost for Host {
    fn platform(&self) -> &(dyn CredentialPlatform + 'static) {
        &self.platform
    }
    fn resource_owner_authority(&self) -> anyhow::Result<OwnerAuthority> {
        HardwareBroker::new(&self.platform, &self.hardware)
            .resource_owner_authority(self.local.as_ref())
    }
    async fn secrets(&self) -> anyhow::Result<&firemage_secrets::Vault> {
        self.vault
            .get_or_try_init(|| async {
                let vault = firemage_secrets::Vault::new(
                    self.platform.db.clone(),
                    &self.platform.config.data_dir(),
                )
                .await?;
                Ok(if self.local.is_some() {
                    vault.with_direct_owner()
                } else {
                    vault
                })
            })
            .await
    }
    async fn resolve_catalog_proxy(
        &self,
        _: &str,
        _: &firemage_orm::upstream_proxies::Model,
    ) -> anyhow::Result<UpstreamProxy> {
        anyhow::bail!("fixture has no catalog proxy")
    }
    async fn validate_provider_source(&self, _: &str, _: &ProviderSource) -> anyhow::Result<()> {
        anyhow::bail!("fixture has no configured credential provider")
    }
    fn ensure_explicit_trust_route(&self, config: &TrustConfiguration) -> anyhow::Result<()> {
        crate::ensure_explicit_trust_route(config)
    }
}

#[derive(Clone)]
pub(crate) struct Fixture {
    platform: Host,
    service: CredentialRuntime,
}

impl std::ops::Deref for Fixture {
    type Target = CredentialRuntime;
    fn deref(&self) -> &CredentialRuntime {
        &self.service
    }
}

impl Fixture {
    pub(crate) fn new(
        db: firemage_queries::DatabaseConnection,
        config: firemage_config::Server,
    ) -> Self {
        Self::from_host(TestHost::new(db, config))
    }
    fn from_host(platform: TestHost) -> Self {
        let platform = Host {
            platform,
            hardware: Default::default(),
            local: None,
            vault: Default::default(),
        };
        let service =
            CredentialRuntime::new(Arc::new(platform.clone()), CredentialState::default());
        Self { platform, service }
    }
    pub(crate) fn restart(&self) -> Self {
        Self::from_host(self.platform.platform.restart())
    }
    pub(crate) async fn record_guest_boot(
        &self,
        vm: &firemage_orm::vms::Model,
        spec: &VmSpec,
    ) -> anyhow::Result<()> {
        self.platform.platform.record_guest_boot(vm, spec).await
    }
    pub(crate) async fn start_egress(
        &self,
    ) -> anyhow::Result<&firemage_egress_proxy::EgressManager> {
        self.platform.platform.start_egress().await
    }
    pub(crate) async fn authorize_locked_resource_owner(
        &mut self,
        owner: &str,
        lock: &Arc<firemage_runtime_host::DataDirectoryLock>,
    ) -> anyhow::Result<()> {
        let actor = HardwareBroker::new(&self.platform.platform, &self.platform.hardware)
            .hardware_actor_for_locked_engine(owner, lock)
            .await?;
        self.platform.local = Some(actor);
        self.platform.vault = Default::default();
        self.service.host = Arc::new(self.platform.clone());
        Ok(())
    }
}
