use crate::FileAssets;
use firemage_wire::{FileAsset, FileAssetGitImport, RemoteResourceSource};
impl FileAssets<'_> {
    pub async fn import_git_asset(
        &self,
        owner: &str,
        input: FileAssetGitImport,
    ) -> anyhow::Result<FileAsset> {
        let (host, owner) = (self.host.owned(), owner.to_owned());
        firemage_runtime_host::spawn_admitted(self.host, async move {
            let assets = FileAssets::new(&*host);
            let import = assets.import_git_asset_owned(&owner, input);
            firemage_trace_context::operation_result(
                firemage_trace_context::Operation::AssetImport,
                import,
            )
            .await
        })?
        .await?
    }
    async fn import_git_asset_owned(
        &self,
        owner: &str,
        input: FileAssetGitImport,
    ) -> anyhow::Result<FileAsset> {
        input.validate()?;
        {
            let _catalog = self.host.lock("file-assets").await;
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
        let _catalog = self.host.lock("file-assets").await;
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
        let publication = firemage_runtime_catalog::Publication::begin(
            self.host,
            firemage_runtime_catalog::Catalog::Assets,
            vec![id.clone()],
        )?;
        let catalog = fetched.catalog;
        let name = id.clone();
        let result = async {
            firemage_runtime_host::spawn_blocking_operation(move || {
                catalog.publish(&name, fetched.download.file)
            })
            .await??;
            fetched.client.ensure_authorized().await?;
            firemage_queries::insert_file_asset_with_source_and_trust(
                self.host.db(),
                row,
                Some(&fetched.source),
                Some(&fetched.publication),
                fetched.host_keys.as_deref().unwrap_or_default(),
            )
            .await
        }
        .await;
        publication.cleanup(self.host).await;
        result?;
        self.file_asset(owner, &id).await
    }
}
