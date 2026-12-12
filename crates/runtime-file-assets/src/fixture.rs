use crate::FileAssets;
pub use crate::{fetch::Fetched, replace::Content, trust::Trust};
use firemage_wire::{FileAsset, RemoteResourceSource};
use std::sync::Arc;

impl FileAssets<'_> {
    /// Fetches a source into the catalog's staging area the way an import or refresh starts.
    pub async fn fetch_staged(
        &self,
        owner: &str,
        id: &str,
        source: RemoteResourceSource,
        revision: Option<Arc<firemage_runtime_catalog::CatalogResourceRevision>>,
        reset: bool,
        cancellation: Option<tokio_util::sync::CancellationToken>,
    ) -> anyhow::Result<Fetched> {
        self.fetch_asset_source(owner, id, source, revision, reset, cancellation)
            .await
    }
    /// Publishes staged bytes the way a replace or refresh ends, for tests of what a swap keeps.
    pub async fn swap_staged(
        &self,
        owner: &str,
        row: firemage_orm::file_assets::Model,
        staged: (firemage_catalog_files::Directory, tempfile::NamedTempFile),
        content: Content<'_>,
    ) -> anyhow::Result<FileAsset> {
        self.swap_content(owner, row, staged, content).await
    }
}
