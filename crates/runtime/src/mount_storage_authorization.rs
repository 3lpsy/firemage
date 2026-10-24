use crate::Runtime;
use firemage_mount_storage::RequestAuthorizer;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[derive(Clone)]
pub(crate) struct Authorization {
    pub(crate) cancelled: Arc<AtomicBool>,
    pub(crate) runtime: Runtime,
    pub(crate) owner: String,
    pub(crate) mount_id: String,
    pub(crate) mount_revision: i64,
    pub(crate) provider_id: String,
    pub(crate) provider_revision: i64,
    pub(crate) proxy: Option<(String, i64)>,
    pub(crate) connection: Option<firemage_wire::OutboundConnection>,
    pub(crate) private_host: Option<String>,
}
#[async_trait::async_trait]
impl RequestAuthorizer for Authorization {
    fn is_revoked(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    async fn routed_client(&self) -> anyhow::Result<Option<firemage_outbound::RoutedClient>> {
        let Some(connection) = &self.connection else {
            return Ok(None);
        };
        let client = self
            .runtime
            .resource_client(&self.owner, connection, None, &[])
            .await?;
        Ok(Some(
            client
                .with_destination_resolver(firemage_outbound::PublicResolver::new(
                    &self.private_host.iter().cloned().collect::<Vec<_>>(),
                ))
                .with_authorizer(Arc::new(self.clone())),
        ))
    }

    async fn ensure_authorized(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            !self.cancelled.load(Ordering::Acquire),
            "mount storage lease revoked"
        );
        self.runtime.ensure_resource_owner(&self.owner).await?;
        let mount =
            firemage_queries::mount_owned(&self.runtime.db, &self.owner, &self.mount_id).await?;
        let provider =
            firemage_queries::credential_provider(&self.runtime.db, &self.owner, &self.provider_id)
                .await?;
        anyhow::ensure!(
            mount.revision == self.mount_revision && provider.revision == self.provider_revision,
            "mount storage authorization changed"
        );
        if let Some((id, revision)) = &self.proxy {
            let proxy = firemage_queries::upstream_proxy(&self.runtime.db, &self.owner, id).await?;
            anyhow::ensure!(
                proxy.revision == *revision,
                "mount upstream proxy authorization changed"
            );
        }
        anyhow::ensure!(
            !self.cancelled.load(Ordering::Acquire),
            "mount storage lease revoked"
        );
        Ok(())
    }
}

#[async_trait::async_trait]
impl firemage_outbound::ConnectionAuthorizer for Authorization {
    async fn ensure_authorized(&self) -> anyhow::Result<()> {
        RequestAuthorizer::ensure_authorized(self).await
    }
}
