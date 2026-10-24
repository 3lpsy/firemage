use crate::Runtime;
use firemage_wire::{FileAsset, Page, PageQuery};

impl Runtime {
    pub async fn file_assets_page(
        &self,
        owner: &str,
        query: &PageQuery,
    ) -> anyhow::Result<Page<FileAsset>> {
        query.validate()?;
        if query.refresh {
            let _guard = self.lock("file-assets").await;
            if firemage_queries::user(&self.db, owner).await?.admin {
                self.discover_file_assets(owner).await?;
            }
        }
        let page = firemage_queries::file_asset_page(&self.db, owner, query).await?;
        let ids = page
            .items
            .iter()
            .map(|row| row.id.clone())
            .collect::<Vec<_>>();
        let counts = firemage_queries::file_asset_usage_counts(&self.db, owner, &ids).await?;
        let sources = self.asset_source_metadata(owner).await?;
        let items = page
            .items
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
            .collect();
        Ok(Page {
            items,
            total: page.total,
            resource_total: page.resource_total,
            page: page.page,
            per_page: page.per_page,
        })
    }
}
