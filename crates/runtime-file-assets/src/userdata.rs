use crate::FileAssets;
use anyhow::Context;
use firemage_wire::{USERDATA_MAX_BYTES, VmSpec, ensure_userdata_text};
use std::io::Read;

impl FileAssets<'_> {
    /// Define and edit check of the userdata asset's bytes. Callers hold the file-assets lock,
    /// which the locking `file_asset_content` would take again.
    pub async fn ensure_userdata_asset_locked(
        &self,
        owner: &str,
        spec: &VmSpec,
    ) -> anyhow::Result<()> {
        self.userdata_text_locked(owner, spec).await.map(drop)
    }

    /// Verified script of the userdata asset, if any; callers hold the file-assets lock.
    pub(super) async fn userdata_text_locked(
        &self,
        owner: &str,
        spec: &VmSpec,
    ) -> anyhow::Result<Option<String>> {
        let Some(id) = &spec.userdata_asset else {
            return Ok(None);
        };
        self.ensure_file_asset(owner, id).await?;
        let row = firemage_queries::file_asset(self.host.db(), owner, id).await?;
        ensure_userdata_size(&row)?;
        let bytes = self
            .file_asset_bytes_locked(owner, id, USERDATA_MAX_BYTES)
            .await?;
        let text = ensure_userdata_text(&bytes)
            .with_context(|| format!("userdata asset {}", row.alias))?;
        Ok(Some(text.to_owned()))
    }

    /// Replace guard: new bytes for an asset a VM boots as userdata must remain a valid script.
    /// Callers hold the file-assets lock and pass the complete staged content.
    pub(super) async fn ensure_userdata_replacement(
        &self,
        owner: &str,
        id: &str,
        staged: &tempfile::NamedTempFile,
        size_bytes: i64,
    ) -> anyhow::Result<()> {
        let mut users = Vec::new();
        for row in firemage_queries::vms(self.host.db(), Some(owner)).await? {
            let spec: VmSpec = serde_json::from_str(&row.spec)?;
            if spec.userdata_asset.as_deref() == Some(id) {
                users.push(row.name);
            }
        }
        let Some(name) = users.first() else {
            return Ok(());
        };
        let file = staged.reopen()?;
        let is_script = size_bytes as u64 <= USERDATA_MAX_BYTES
            && firemage_runtime_host::spawn_blocking_operation(move || {
                let mut bytes = Vec::new();
                file.take(USERDATA_MAX_BYTES + 1).read_to_end(&mut bytes)?;
                anyhow::Ok(ensure_userdata_text(&bytes).is_ok())
            })
            .await??;
        firemage_errors::ensure_valid!(
            is_script,
            "asset is the userdata of VM {name}; userdata must be UTF-8 text up to 4 MiB without NUL bytes"
        );
        Ok(())
    }
}

/// The row size check that runs before any userdata asset content is read.
pub(super) fn ensure_userdata_size(row: &firemage_orm::file_assets::Model) -> anyhow::Result<()> {
    firemage_errors::ensure_valid!(
        row.size_bytes as u64 <= USERDATA_MAX_BYTES,
        "userdata asset {} exceeds 4 MiB",
        row.alias
    );
    Ok(())
}
