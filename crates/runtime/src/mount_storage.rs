use crate::{Runtime, mount_storage_authorization::Authorization};
use firemage_mount_storage::{S3Endpoint, S3Storage, StorageGrant};
use firemage_wire::{MountDefinition, MountSource};
use std::{
    os::unix::net::UnixStream,
    sync::{Arc, atomic::AtomicBool},
};

#[cfg(test)]
#[path = "tests/mount_storage_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "tests/mount_storage_refresh_tests.rs"]
mod refresh_tests;

impl Runtime {
    /// The worker receives one scoped endpoint socket. Cloud credentials stay in this broker.
    pub(crate) async fn mount_source_stream(
        &self,
        owner: &str,
        mount_id: &str,
        definition: &MountDefinition,
        requested_epoch: Option<u64>,
    ) -> anyhow::Result<(UnixStream, String, u64)> {
        // Cloud setup has large request futures; keep them off each VM lifecycle future.
        Box::pin(self.create_mount_source_stream(owner, mount_id, definition, requested_epoch))
            .await
    }

    async fn create_mount_source_stream(
        &self,
        owner: &str,
        mount_id: &str,
        definition: &MountDefinition,
        requested_epoch: Option<u64>,
    ) -> anyhow::Result<(UnixStream, String, u64)> {
        self.stop_mount_storage_broker(mount_id).await?;
        definition.ensure_valid().map_err(anyhow::Error::msg)?;
        let MountSource::S3 {
            backend,
            endpoint,
            region,
            bucket,
            prefix,
            credential_provider,
            upstream_proxy,
            connection,
        } = &definition.source
        else {
            anyhow::bail!("mount source is not object storage")
        };
        let row = firemage_queries::mount_owned(&self.db, owner, mount_id).await?;
        anyhow::ensure!(
            serde_json::from_str::<MountDefinition>(&row.spec)? == *definition,
            "mount source changed"
        );
        let host = self.config.mount_policy();
        let granted = host
            .object_storage
            .iter()
            .find(|grant| {
                grant.endpoint.trim_end_matches('/') == endpoint.trim_end_matches('/')
                    && grant.bucket == *bucket
                    && (grant.prefix.is_empty()
                        || grant.prefix.trim_end_matches('/') == prefix.trim_end_matches('/')
                        || prefix.starts_with(&format!("{}/", grant.prefix.trim_end_matches('/'))))
            })
            .ok_or_else(|| anyhow::anyhow!("object storage source is not host-authorized"))?;
        let provider =
            firemage_queries::credential_provider(&self.db, owner, credential_provider).await?;
        let source = serde_json::from_str(&provider.spec)?;
        let resolver = Arc::new(self.credentials_resolver(owner)?);
        let secrets = Arc::new(self.secrets().await?.scoped(owner.into()));
        anyhow::ensure!(
            connection.is_some() && upstream_proxy.is_none(),
            "S3 connection must explicitly select Direct or an owned proxy"
        );
        let epoch = requested_epoch.unwrap_or_else(|| {
            u64::from_le_bytes(
                uuid::Uuid::new_v4().as_bytes()[..8]
                    .try_into()
                    .expect("UUID prefix"),
            )
            .max(1)
        });
        anyhow::ensure!(epoch > 0, "invalid object source epoch");
        let grant = StorageGrant {
            mount_id: mount_id.into(),
            epoch,
            backend: *backend,
            endpoint: endpoint.clone(),
            region: region.clone(),
            bucket: bucket.clone(),
            prefix: prefix.clone(),
            provider: source,
            limits: definition.limits.clone(),
            include: definition.include.clone(),
            ignore: definition.ignore.clone(),
            allow_http: granted.allow_http,
            allow_private: granted.allow_private,
            allow_uncoordinated_writes: granted.allow_uncoordinated_writes,
        };
        let cancelled = Arc::new(AtomicBool::new(false));
        anyhow::ensure!(
            !granted.require_proxy
                || connection.as_ref().is_some_and(|connection| {
                    matches!(connection.route, firemage_wire::OutboundRoute::Proxy { .. })
                }),
            "object storage source requires an upstream proxy"
        );
        let authorizer = Arc::new(Authorization {
            cancelled: cancelled.clone(),
            runtime: self.clone(),
            owner: owner.into(),
            mount_id: mount_id.into(),
            mount_revision: row.revision,
            provider_id: credential_provider.clone(),
            provider_revision: provider.revision,
            proxy: None,
            connection: connection.clone(),
            private_host: if granted.allow_private {
                Some(
                    url::Url::parse(endpoint)?
                        .host_str()
                        .ok_or_else(|| anyhow::anyhow!("object host missing"))?
                        .to_owned(),
                )
            } else {
                None
            },
        });
        let mut storage = S3Storage::new_routed(grant, resolver, secrets, authorizer)?;
        storage.ensure_namespace().await?;
        storage.recover_uploads().await?;
        let capabilities = storage.verify_capabilities().await?;
        anyhow::ensure!(
            granted.allow_uncoordinated_writes
                || capabilities.conditional_put
                    && capabilities.conditional_delete
                    && capabilities.conditional_complete,
            "object backend lacks required conditional writes; coordinator-only mode requires host authorization"
        );
        let (worker, broker) = UnixStream::pair()?;
        broker.set_write_timeout(Some(definition.limits.operation_timeout()))?;
        let stop_socket = broker.try_clone()?;
        let endpoint_id = mount_id.to_owned();
        let expected_id = endpoint_id.clone();
        let limits = definition.limits.clone();
        let thread = std::thread::Builder::new()
            .name("mount-storage".into())
            .spawn(move || {
                let result = firemage_mount_protocol::serve_with_timeout(
                    broker,
                    limits,
                    move |id, got_epoch| {
                        if id != expected_id || epoch != got_epoch {
                            return Err(std::io::Error::other(
                                "storage endpoint authorization mismatch",
                            ));
                        }
                        Ok(Box::new(S3Endpoint::new(storage)?)
                            as Box<dyn firemage_mount_sync::Endpoint>)
                    },
                    |_| {
                        Err(std::io::Error::other(
                            "storage sources have no workload barrier",
                        ))
                    },
                    firemage_mount_protocol::socket_timeout,
                );
                if let Err(error) = result {
                    tracing::debug!(error=%error,"mount storage endpoint disconnected");
                }
            })?;
        self.mount_storage_brokers.lock().await.insert(
            mount_id.into(),
            crate::mounts::StorageBroker {
                cancelled,
                socket: stop_socket,
                thread,
            },
        );
        Ok((worker, endpoint_id, epoch))
    }
}
