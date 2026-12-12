use crate::FileAssets;
use firemage_wire::{FileAsset, VmSpec};
use sha2::{Digest, Sha256};
use std::io::Read;

impl FileAssets<'_> {
    pub fn file_catalog(&self) -> anyhow::Result<firemage_catalog_files::Directory> {
        firemage_catalog_files::Directory::open(
            &self.host.config().asset_dir(),
            0,
            self.host.config().asset_max_bytes(),
        )
    }
    pub async fn file_assets(&self, owner: &str) -> anyhow::Result<Vec<FileAsset>> {
        let rows = firemage_queries::file_assets(self.host.db(), owner).await?;
        let sources = self.asset_source_metadata(owner).await?;
        let mut counts = std::collections::HashMap::<String, usize>::new();
        for row in firemage_queries::vms(self.host.db(), Some(owner)).await? {
            let spec: VmSpec = serde_json::from_str(&row.spec)?;
            let ids: std::collections::HashSet<_> = spec.asset_ids().collect();
            for id in ids {
                *counts.entry(id.to_owned()).or_default() += 1;
            }
        }
        Ok(rows
            .into_iter()
            .map(|row| FileAsset {
                source_kind: sources
                    .get(&row.id)
                    .map_or(Default::default(), |source| source.0),
                resolved_commit: sources.get(&row.id).and_then(|source| source.1.clone()),
                vm_count: counts.get(&row.id).copied().unwrap_or_default(),
                id: row.id,
                alias: row.alias,
                filename: row.filename,
                size_bytes: row.size_bytes as u64,
                sha256: row.sha256,
                created_at: row.created_at,
                updated_at: row.updated_at,
            })
            .collect())
    }
    pub async fn file_asset(&self, owner: &str, id: &str) -> anyhow::Result<FileAsset> {
        firemage_queries::file_asset(self.host.db(), owner, id).await?;
        self.file_assets(owner)
            .await?
            .into_iter()
            .find(|row| row.id == id)
            .ok_or_else(|| firemage_queries::NotFound("asset").into())
    }
    pub(super) async fn ensure_asset_alias_available(
        &self,
        owner: &str,
        alias: &str,
        current: Option<&str>,
    ) -> anyhow::Result<()> {
        firemage_wire::ensure_asset_alias(alias)?;
        let rows = firemage_queries::file_assets(self.host.db(), owner).await?;
        // New and renamed aliases follow the 0.23 rule; an unchanged stored alias stays.
        let previous = rows.iter().find(|row| Some(row.id.as_str()) == current);
        firemage_wire::ensure_alias_change(
            "asset alias",
            alias,
            previous.map(|row| row.alias.as_str()),
        )?;
        firemage_errors::ensure_state!(
            !rows
                .iter()
                .any(|row| row.alias == alias && Some(row.id.as_str()) != current),
            "an asset with this alias already exists"
        );
        Ok(())
    }
    pub async fn alias_file_asset(
        &self,
        owner: &str,
        id: &str,
        alias: &str,
    ) -> anyhow::Result<FileAsset> {
        let _guard = self.host.lock("file-assets").await;
        firemage_queries::file_asset(self.host.db(), owner, id).await?;
        self.ensure_asset_alias_available(owner, alias, Some(id))
            .await?;
        firemage_queries::alias_file_asset(self.host.db(), owner, id, alias).await?;
        self.file_asset(owner, id).await
    }
    pub(super) async fn delete_file_asset_owned(
        &self,
        owner: &str,
        id: &str,
    ) -> anyhow::Result<()> {
        let _guard = self.host.lock("file-assets").await;
        let row = self.file_asset(owner, id).await?;
        firemage_errors::ensure_state!(
            row.vm_count == 0,
            "asset is used by {} VM(s) as an attachment or userdata; detach it or delete those VM definitions first",
            row.vm_count
        );
        // A reduced upload limit must not prevent deleting an older, larger file.
        let stored = firemage_queries::file_asset(self.host.db(), owner, id).await?;
        firemage_catalog_files::Directory::open(&self.host.config().asset_dir(), 0, u64::MAX)?;
        let publication = firemage_runtime_catalog::Publication::begin(
            self.host,
            firemage_runtime_catalog::Catalog::Assets,
            vec![stored.storage_name.unwrap_or_else(|| id.to_owned())],
        )?;
        // The row goes first so a failed unlink never leaves a record without its bytes.
        let deleted = firemage_queries::delete_file_asset(self.host.db(), owner, id).await;
        let cleanup = publication.reconcile(self.host).await;
        deleted?;
        cleanup
    }
    /// The row and an open handle, taken under the lock; the bytes stream and are verified
    /// after it is released, so a large download never holds up VM starts or edits.
    pub async fn file_asset_download(
        &self,
        owner: &str,
        id: &str,
    ) -> anyhow::Result<super::FileAssetDownload> {
        let _guard = self.host.lock("file-assets").await;
        let row = firemage_queries::file_asset(self.host.db(), owner, id).await?;
        let file = self
            .file_catalog()?
            .file(row.storage_name.as_deref().unwrap_or(id))?;
        let size_bytes = u64::try_from(row.size_bytes)?;
        Ok(super::FileAssetDownload {
            filename: row.filename,
            content: super::VerifiedContent::new(file, size_bytes, row.sha256.clone()),
            sha256: row.sha256,
            size_bytes,
        })
    }
    /// Verified bytes of one asset, read under the catalog lock.
    pub async fn file_asset_content(&self, owner: &str, id: &str) -> anyhow::Result<Vec<u8>> {
        let _guard = self.host.lock("file-assets").await;
        self.file_asset_content_locked(owner, id).await
    }
    // Callers hold the file-assets lock.
    pub async fn file_asset_content_locked(
        &self,
        owner: &str,
        id: &str,
    ) -> anyhow::Result<Vec<u8>> {
        self.file_asset_bytes_locked(owner, id, u64::MAX).await
    }
    /// Verified bytes, reading at most `limit` (and the upload limit) plus one byte.
    /// Callers hold the file-assets lock and check the row size against `limit` first.
    pub async fn file_asset_bytes_locked(
        &self,
        owner: &str,
        id: &str,
        limit: u64,
    ) -> anyhow::Result<Vec<u8>> {
        let row = firemage_queries::file_asset(self.host.db(), owner, id).await?;
        let catalog = self.file_catalog()?;
        let file = catalog.file(row.storage_name.as_deref().unwrap_or(id))?;
        let maximum = self.host.config().asset_max_bytes().min(limit);
        firemage_runtime_host::spawn_blocking_operation(move || {
            let mut bytes = Vec::new();
            file.take(maximum + 1).read_to_end(&mut bytes)?;
            firemage_errors::ensure_state!(
                bytes.len() as u64 <= maximum
                    && bytes.len() as i64 == row.size_bytes
                    && hex::encode(Sha256::digest(&bytes)) == row.sha256,
                "asset contents changed on disk; upload a new asset"
            );
            Ok(bytes)
        })
        .await?
    }
}
