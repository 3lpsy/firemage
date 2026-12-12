use crate::FileAssets;
use firemage_wire::{AssetSourceKind, RemoteResourceSource, ResourceSourceKind};
use std::collections::HashMap;

impl FileAssets<'_> {
    pub async fn asset_source_metadata(
        &self,
        owner: &str,
    ) -> anyhow::Result<HashMap<String, (AssetSourceKind, Option<String>)>> {
        let mut sources = HashMap::new();
        for row in firemage_queries::owner_catalog_sources(self.host.db(), owner).await? {
            if row.resource_kind != ResourceSourceKind::FileAsset.as_str() {
                continue;
            }
            let source: RemoteResourceSource = serde_json::from_str(&row.source)?;
            sources.insert(
                row.resource_id,
                (
                    if source.git.is_some() {
                        AssetSourceKind::Git
                    } else {
                        AssetSourceKind::Url
                    },
                    source.resolved_commit,
                ),
            );
        }
        Ok(sources)
    }
    pub async fn ensure_file_asset(&self, owner: &str, id: &str) -> anyhow::Result<()> {
        firemage_queries::file_asset(self.host.db(), owner, id).await?;
        if let Some(row) =
            firemage_queries::resource_source(self.host.db(), ResourceSourceKind::FileAsset, id)
                .await?
        {
            let source: RemoteResourceSource = serde_json::from_str(&row.source)?;
            firemage_errors::ensure_valid!(
                source.git.is_none(),
                "Git directory assets cannot be used as individual files"
            );
        }
        Ok(())
    }

    // Callers hold file-assets through source removal, excluding concurrent VM binding edits.
    pub(super) async fn ensure_asset_source_removable(
        &self,
        owner: &str,
        id: &str,
    ) -> anyhow::Result<()> {
        for row in firemage_queries::vms(self.host.db(), Some(owner)).await? {
            let spec: firemage_wire::VmSpec = serde_json::from_str(&row.spec)?;
            let is_required = spec
                .attachments
                .iter()
                .any(|attachment| attachment.asset_id == id && !attachment.refresh.is_cached())
                || spec.userdata_asset.as_deref() == Some(id)
                    && !spec.userdata_asset_refresh.is_cached();
            firemage_errors::ensure_state!(
                !is_required,
                "asset source is required for refresh on start by VM {}; switch its refresh policy to cached or replace from URL",
                row.name
            );
        }
        Ok(())
    }
}
