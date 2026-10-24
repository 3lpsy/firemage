use crate::Runtime;
use firemage_wire::{FileAsset, FileAssetGitImport, RemoteResourceSource};
impl Runtime {
    pub async fn import_git_asset(
        &self,
        owner: &str,
        input: FileAssetGitImport,
    ) -> anyhow::Result<FileAsset> {
        let (runtime, owner) = (self.clone(), owner.to_owned());
        self.spawn_operation(async move { runtime.import_git_asset_owned(&owner, input).await })?
            .await?
    }
    async fn import_git_asset_owned(
        &self,
        owner: &str,
        input: FileAssetGitImport,
    ) -> anyhow::Result<FileAsset> {
        input.validate()?;
        {
            let _catalog = self.lock("file-assets").await;
            self.ensure_asset_alias_available(owner, &input.alias, None)
                .await?;
        }
        let id = uuid::Uuid::new_v4().to_string();
        let source = RemoteResourceSource {
            url: firemage_wire::normalize_git_url(&input.url)?,
            sha256: None,
            connection: input.connection,
            auth: input.auth,
            git: Some(input.git),
            resolved_commit: None,
        };
        // First-import pins remain staged until the asset and source commit together.
        let fetched = self
            .fetch_asset_source(owner, &id, source, None, true, None)
            .await?;
        let _catalog = self.lock("file-assets").await;
        self.ensure_asset_alias_available(owner, &input.alias, None)
            .await?;
        fetched.client.ensure_authorized().await?;
        let row = firemage_orm::file_assets::Model {
            id: id.clone(),
            owner_id: owner.into(),
            filename: format!("{}.tar", input.alias),
            alias: input.alias,
            storage_name: None,
            size_bytes: fetched.download.size_bytes as i64,
            sha256: fetched.download.sha256,
            created_at: firemage_queries::now(),
            updated_at: firemage_queries::now(),
        };
        let publication = crate::catalog_publication::Publication::begin(
            self,
            crate::catalog_publication::Catalog::Assets,
            vec![id.clone()],
        )?;
        let catalog = fetched.catalog;
        let name = id.clone();
        let result = async {
            crate::spawn_blocking_operation(move || catalog.publish(&name, fetched.download.file))
                .await??;
            fetched.client.ensure_authorized().await?;
            firemage_queries::insert_file_asset_with_source_and_trust(
                &self.db,
                row,
                Some(&fetched.source),
                Some(&fetched.publication),
                fetched.host_keys.as_deref().unwrap_or_default(),
            )
            .await
        }
        .await;
        publication.cleanup(self).await;
        result?;
        self.file_asset(owner, &id).await
    }
}
