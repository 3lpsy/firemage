use crate::Runtime;
use firemage_wire::{FileAsset, FileAssetReplace};
use sha2::{Digest, Sha256};

impl Runtime {
    // Swap an asset's bytes under the catalog lock so no prepare reads a half-written file.
    // Running guests keep the seed they booted with; the next prepare copies the new bytes.
    pub async fn replace_file_asset(
        &self,
        owner: &str,
        id: &str,
        input: FileAssetReplace,
        bytes: impl AsRef<[u8]> + Send + 'static,
    ) -> anyhow::Result<FileAsset> {
        input.validate()?;
        let maximum = self.config.asset_max_bytes();
        anyhow::ensure!(
            bytes.as_ref().len() as u64 <= maximum,
            "asset exceeds {maximum} bytes"
        );
        let _guard = self.lock("file-assets").await;
        let row = firemage_queries::file_asset(&self.db, owner, id).await?;
        let size_bytes = bytes.as_ref().len() as i64;
        let catalog = self.file_catalog()?;
        let name = row.storage_name.clone().unwrap_or_else(|| row.id.clone());
        let sha256 = tokio::task::spawn_blocking(move || {
            let sha256 = hex::encode(Sha256::digest(bytes.as_ref()));
            catalog.overwrite(&name, bytes.as_ref())?;
            anyhow::Ok(sha256)
        })
        .await??;
        firemage_queries::replace_file_asset(
            &self.db,
            owner,
            id,
            firemage_queries::ReplacedContent {
                filename: input.filename.as_deref(),
                size_bytes,
                sha256: &sha256,
                updated_at: firemage_queries::now(),
            },
        )
        .await?;
        self.file_asset(owner, id).await
    }
}
