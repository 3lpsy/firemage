use crate::Runtime;
use firemage_wire::{FileAsset, FileAssetSourceUpdate, RemoteResourceSource, ResourceSourceKind};
use std::sync::Arc;

impl Runtime {
    pub async fn refresh_file_asset(&self, owner: &str, id: &str) -> anyhow::Result<FileAsset> {
        let (runtime, owner, id) = (self.clone(), owner.to_owned(), id.to_owned());
        self.spawn_operation(
            async move { runtime.refresh_asset_source(&owner, &id, None, None).await },
        )?
        .await?
    }
    pub async fn update_file_asset_source(
        &self,
        owner: &str,
        id: &str,
        input: FileAssetSourceUpdate,
    ) -> anyhow::Result<FileAsset> {
        let (runtime, owner, id) = (self.clone(), owner.to_owned(), id.to_owned());
        self.spawn_operation(async move {
            runtime
                .refresh_asset_source(&owner, &id, Some(input), None)
                .await
        })?
        .await?
    }
    pub(crate) async fn refresh_asset_source(
        &self,
        owner: &str,
        id: &str,
        input: Option<FileAssetSourceUpdate>,
        cancellation: Option<tokio_util::sync::CancellationToken>,
    ) -> anyhow::Result<FileAsset> {
        firemage_wire::ensure_asset_id(id)?;
        let lock_name = format!("asset-fetch:{owner}:{id}");
        let _fetch = if let Some(token) = &cancellation {
            tokio::select! { biased;
                _ = token.cancelled() => anyhow::bail!("asset refresh cancelled"),
                guard = self.lock(&lock_name) => guard,
            }
        } else {
            self.lock(&lock_name).await
        };
        let (before, revision) = {
            let _catalog = self.lock("file-assets").await;
            (
                firemage_queries::file_asset(&self.db, owner, id).await?,
                Arc::new(
                    crate::resource_revision::CatalogResourceRevision::capture(
                        self,
                        ResourceSourceKind::FileAsset,
                        id,
                    )
                    .await?,
                ),
            )
        };
        let expected = revision
            .expected()
            .ok_or_else(|| anyhow::anyhow!("asset has no remote source to refresh"))?;
        anyhow::ensure!(
            expected.owner_id == owner,
            "asset source belongs to another owner"
        );
        let mut source: RemoteResourceSource = serde_json::from_str(&expected.source)?;
        let mut reset = false;
        if let Some(input) = input {
            if u64::try_from(expected.revision)? != input.revision {
                return Err(firemage_queries::CatalogRevisionConflict.into());
            }
            anyhow::ensure!(
                source.git.is_some() == input.git.is_some(),
                "asset source kind cannot change"
            );
            reset = input.reset_host_key;
            anyhow::ensure!(
                !reset
                    || input
                        .auth
                        .ssh
                        .as_ref()
                        .is_some_and(|auth| auth.host_key == firemage_wire::GitHostKeyPolicy::Tofu),
                "reset_host_key requires SSH TOFU verification"
            );
            if let Some(url) = input.url {
                source.url = if source.git.is_some() {
                    firemage_wire::normalize_git_url(&url)?
                } else {
                    url
                };
            }
            source.sha256 = input.sha256;
            source.connection = input.connection;
            source.auth = input.auth;
            source.git = input.git;
        }
        let fetched = self
            .fetch_asset_source(
                owner,
                id,
                source,
                Some(revision.clone()),
                reset,
                cancellation.clone(),
            )
            .await?;
        let _catalog = self.lock("file-assets").await;
        let current = firemage_queries::file_asset(&self.db, owner, id).await?;
        if current != before {
            return Err(firemage_queries::CatalogRevisionConflict.into());
        }
        fetched.client.ensure_authorized().await?;
        self.swap_content(
            owner,
            current,
            (fetched.catalog, fetched.download.file),
            super::replace::Content {
                client: Some(&fetched.client),
                cancellation: cancellation.as_ref(),
                host_keys: fetched.host_keys.as_deref(),
                authorization: Some(&fetched.publication),
                source: Some(&fetched.source),
                expected_source: revision.expected(),
                filename: None,
                size_bytes: fetched.download.size_bytes as i64,
                sha256: &fetched.download.sha256,
            },
        )
        .await
    }
    pub(crate) async fn refresh_attachment_sources(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &firemage_wire::VmSpec,
    ) -> anyhow::Result<()> {
        let mut ids = std::collections::BTreeSet::new();
        ids.extend(
            spec.attachments
                .iter()
                .filter(|attachment| {
                    attachment.refresh == firemage_wire::AssetRefreshPolicy::OnStart
                })
                .map(|attachment| attachment.asset_id.as_str()),
        );
        if spec.userdata_asset_refresh == firemage_wire::AssetRefreshPolicy::OnStart {
            ids.extend(spec.userdata_asset.as_deref());
        }
        for id in ids {
            self.ensure_live_update_active(&row.id)?;
            self.refresh_asset_source(
                &row.owner_id,
                id,
                None,
                Some(self.live_update_token(&row.id)),
            )
            .await?;
        }
        Ok(())
    }
}
