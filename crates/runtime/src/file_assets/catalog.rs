use crate::Runtime;
use firemage_wire::{FileAsset, FileAssetUpload, VmSpec};
use sha2::{Digest, Sha256};
use std::io::Read;

/// One asset's bytes as stored, with the display filename and the sha256 they were checked against.
pub struct FileAssetDownload {
    pub filename: String,
    pub sha256: String,
    pub bytes: Vec<u8>,
}

impl Runtime {
    pub(crate) fn file_catalog(&self) -> anyhow::Result<firemage_catalog_files::Directory> {
        firemage_catalog_files::Directory::open(
            &self.config.asset_dir(),
            0,
            self.config.asset_max_bytes(),
        )
    }
    pub async fn file_assets(&self, owner: &str) -> anyhow::Result<Vec<FileAsset>> {
        let rows = firemage_queries::file_assets(&self.db, owner).await?;
        let sources = self.asset_source_metadata(owner).await?;
        let mut counts = std::collections::HashMap::<String, usize>::new();
        for row in firemage_queries::vms(&self.db, Some(owner)).await? {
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
        firemage_queries::file_asset(&self.db, owner, id).await?;
        self.file_assets(owner)
            .await?
            .into_iter()
            .find(|row| row.id == id)
            .ok_or_else(|| firemage_queries::NotFound("asset").into())
    }
    pub(super) async fn upload_file_asset_owned(
        &self,
        owner: &str,
        input: FileAssetUpload,
        bytes: impl AsRef<[u8]> + Send + 'static,
    ) -> anyhow::Result<FileAsset> {
        input.validate()?;
        anyhow::ensure!(
            bytes.as_ref().len() as u64 <= self.config.asset_max_bytes(),
            "asset exceeds {} bytes",
            self.config.asset_max_bytes()
        );
        let _guard = self.lock("file-assets").await;
        firemage_queries::user(&self.db, owner).await?;
        self.ensure_asset_alias_available(owner, &input.alias, None)
            .await?;
        let size_bytes = bytes.as_ref().len() as i64;
        let catalog = self.file_catalog()?;
        let id = uuid::Uuid::new_v4().to_string();
        let publication = crate::catalog_publication::Publication::begin(
            self,
            crate::catalog_publication::Catalog::Assets,
            vec![id.clone()],
        )?;
        let filename = id.clone();
        let sha256 = crate::spawn_blocking_operation(move || {
            let sha256 = hex::encode(Sha256::digest(bytes.as_ref()));
            catalog.upload(&filename, bytes.as_ref())?;
            anyhow::Ok(sha256)
        })
        .await??;
        let row = firemage_orm::file_assets::Model {
            id: id.clone(),
            owner_id: owner.into(),
            alias: input.alias,
            filename: input.filename,
            storage_name: None,
            size_bytes,
            sha256,
            created_at: firemage_queries::now(),
            updated_at: firemage_queries::now(),
        };
        let recorded = firemage_queries::insert_file_asset(&self.db, row).await;
        publication.cleanup(self).await;
        recorded?;
        self.file_asset(owner, &id).await
    }
    pub(super) async fn ensure_asset_alias_available(
        &self,
        owner: &str,
        alias: &str,
        current: Option<&str>,
    ) -> anyhow::Result<()> {
        firemage_wire::ensure_asset_alias(alias)?;
        let rows = firemage_queries::file_assets(&self.db, owner).await?;
        // New and renamed aliases follow the 0.23 rule; an unchanged stored alias stays.
        let previous = rows.iter().find(|row| Some(row.id.as_str()) == current);
        firemage_wire::ensure_alias_change(
            "asset alias",
            alias,
            previous.map(|row| row.alias.as_str()),
        )?;
        anyhow::ensure!(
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
        let _guard = self.lock("file-assets").await;
        firemage_queries::file_asset(&self.db, owner, id).await?;
        self.ensure_asset_alias_available(owner, alias, Some(id))
            .await?;
        firemage_queries::alias_file_asset(&self.db, owner, id, alias).await?;
        self.file_asset(owner, id).await
    }
    pub(super) async fn delete_file_asset_owned(
        &self,
        owner: &str,
        id: &str,
    ) -> anyhow::Result<()> {
        let _guard = self.lock("file-assets").await;
        let row = self.file_asset(owner, id).await?;
        anyhow::ensure!(
            row.vm_count == 0,
            "asset is used by {} VM(s) as an attachment or userdata; detach it or delete those VM definitions first",
            row.vm_count
        );
        // A reduced upload limit must not prevent deleting an older, larger file.
        let stored = firemage_queries::file_asset(&self.db, owner, id).await?;
        firemage_catalog_files::Directory::open(&self.config.asset_dir(), 0, u64::MAX)?;
        let publication = crate::catalog_publication::Publication::begin(
            self,
            crate::catalog_publication::Catalog::Assets,
            vec![stored.storage_name.unwrap_or_else(|| id.to_owned())],
        )?;
        // The row goes first so a failed unlink never leaves a record without its bytes.
        let deleted = firemage_queries::delete_file_asset(&self.db, owner, id).await;
        let cleanup = publication.reconcile(self).await;
        deleted?;
        cleanup
    }
    /// Verified bytes with the filename and sha256 they match, read under one lock for downloads.
    pub async fn file_asset_download(
        &self,
        owner: &str,
        id: &str,
    ) -> anyhow::Result<FileAssetDownload> {
        let _guard = self.lock("file-assets").await;
        let row = firemage_queries::file_asset(&self.db, owner, id).await?;
        let bytes = self.file_asset_content_locked(owner, id).await?;
        Ok(FileAssetDownload {
            filename: row.filename,
            sha256: row.sha256,
            bytes,
        })
    }
    /// Verified bytes of one asset, read under the catalog lock.
    pub async fn file_asset_content(&self, owner: &str, id: &str) -> anyhow::Result<Vec<u8>> {
        let _guard = self.lock("file-assets").await;
        self.file_asset_content_locked(owner, id).await
    }
    // Callers hold the file-assets lock.
    pub(crate) async fn file_asset_content_locked(
        &self,
        owner: &str,
        id: &str,
    ) -> anyhow::Result<Vec<u8>> {
        self.file_asset_bytes_locked(owner, id, u64::MAX).await
    }
    /// Verified bytes, reading at most `limit` (and the upload limit) plus one byte.
    /// Callers hold the file-assets lock and check the row size against `limit` first.
    pub(crate) async fn file_asset_bytes_locked(
        &self,
        owner: &str,
        id: &str,
        limit: u64,
    ) -> anyhow::Result<Vec<u8>> {
        let row = firemage_queries::file_asset(&self.db, owner, id).await?;
        let catalog = self.file_catalog()?;
        let file = catalog.file(row.storage_name.as_deref().unwrap_or(id))?;
        let maximum = self.config.asset_max_bytes().min(limit);
        crate::spawn_blocking_operation(move || {
            let mut bytes = Vec::new();
            file.take(maximum + 1).read_to_end(&mut bytes)?;
            anyhow::ensure!(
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
