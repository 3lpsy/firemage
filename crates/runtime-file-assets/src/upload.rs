use crate::{FileAssets, replace::Content};
use firemage_catalog_files::{Directory, Staged, Upload};
use firemage_wire::{FileAsset, FileAssetReplace, FileAssetUpload};

// Uploads check their target, stream into a catalog temporary without the `file-assets` lock,
// then take the lock only to recheck and publish. A dropped caller discards the temporary.
impl FileAssets<'_> {
    pub async fn upload_file_asset(
        &self,
        owner: &str,
        input: FileAssetUpload,
        body: impl Into<Upload>,
    ) -> anyhow::Result<FileAsset> {
        input.validate()?;
        firemage_queries::user(self.host.db(), owner).await?;
        {
            let _guard = self.host.lock("file-assets").await;
            self.ensure_asset_alias_available(owner, &input.alias, None)
                .await?;
        }
        let catalog = self.file_catalog()?;
        let staged = catalog.stage(body.into()).await?;
        let (host, owner) = (self.host.owned(), owner.to_owned());
        // Publication and its catalog lock outlive a disconnected caller.
        firemage_runtime_host::spawn_operation(async move {
            FileAssets::new(&*host)
                .publish_upload_owned(&owner, input, catalog, staged)
                .await
        })
        .await?
    }

    // Swap an asset's bytes; see `swap_content` for the commit order. Running guests keep the
    // seed they booted with; the next prepare copies the new bytes.
    pub async fn replace_file_asset(
        &self,
        owner: &str,
        id: &str,
        input: FileAssetReplace,
        body: impl Into<Upload>,
    ) -> anyhow::Result<FileAsset> {
        self.replace_file_asset_if_match(owner, id, input, body, None)
            .await
    }

    // `expected_sha256` is checked against the row before any bytes are staged and again
    // under the lock that swaps them in.
    pub(super) async fn replace_file_asset_if_match(
        &self,
        owner: &str,
        id: &str,
        input: FileAssetReplace,
        body: impl Into<Upload>,
        expected_sha256: Option<&str>,
    ) -> anyhow::Result<FileAsset> {
        input.validate()?;
        self.ensure_file_asset(owner, id).await?;
        {
            let _guard = self.host.lock("file-assets").await;
            self.ensure_replace_target(owner, id, expected_sha256)
                .await?;
        }
        let catalog = self.file_catalog()?;
        let staged = catalog.stage(body.into()).await?;
        let (host, owner, id, expected) = (
            self.host.owned(),
            owner.to_owned(),
            id.to_owned(),
            expected_sha256.map(str::to_owned),
        );
        // Publication and its catalog lock outlive a disconnected caller.
        firemage_runtime_host::spawn_operation(async move {
            FileAssets::new(&*host)
                .replace_staged_owned(&owner, &id, input, expected.as_deref(), catalog, staged)
                .await
        })
        .await?
    }

    // `staged` is dropped before `catalog`, whose descriptor names its temporary.
    async fn publish_upload_owned(
        &self,
        owner: &str,
        input: FileAssetUpload,
        catalog: Directory,
        staged: Staged,
    ) -> anyhow::Result<FileAsset> {
        let _guard = self.host.lock("file-assets").await;
        firemage_queries::user(self.host.db(), owner).await?;
        self.ensure_asset_alias_available(owner, &input.alias, None)
            .await?;
        let id = uuid::Uuid::new_v4().to_string();
        let publication = firemage_runtime_catalog::Publication::begin(
            self.host,
            firemage_runtime_catalog::Catalog::Assets,
            vec![id.clone()],
        )?;
        let Staged {
            file,
            size_bytes,
            sha256,
        } = staged;
        let name = id.clone();
        firemage_runtime_host::spawn_blocking_operation(move || catalog.publish(&name, file))
            .await??;
        let row = firemage_orm::file_assets::Model {
            id: id.clone(),
            owner_id: owner.into(),
            alias: input.alias,
            filename: input.filename,
            storage_name: None,
            size_bytes: size_bytes as i64,
            sha256,
            created_at: firemage_queries::now(),
            updated_at: firemage_queries::now(),
        };
        let recorded = firemage_queries::insert_file_asset(self.host.db(), row).await;
        publication.cleanup(self.host).await;
        recorded?;
        self.file_asset(owner, &id).await
    }

    // `staged` is dropped before `catalog`, whose descriptor names its temporary.
    async fn replace_staged_owned(
        &self,
        owner: &str,
        id: &str,
        input: FileAssetReplace,
        expected_sha256: Option<&str>,
        catalog: Directory,
        staged: Staged,
    ) -> anyhow::Result<FileAsset> {
        let _guard = self.host.lock("file-assets").await;
        let (row, previous_source) = self
            .ensure_replace_target(owner, id, expected_sha256)
            .await?;
        let content = Content {
            client: None,
            cancellation: None,
            host_keys: None,
            authorization: None,
            source: None,
            expected_source: previous_source.as_ref(),
            filename: input.filename.as_deref(),
            size_bytes: staged.size_bytes as i64,
            sha256: &staged.sha256,
        };
        self.swap_content(owner, row, (catalog, staged.file), content)
            .await
    }

    // Callers hold the file-assets lock. A recorded source must be removable before a replace.
    async fn ensure_replace_target(
        &self,
        owner: &str,
        id: &str,
        expected_sha256: Option<&str>,
    ) -> anyhow::Result<(
        firemage_orm::file_assets::Model,
        Option<firemage_orm::resource_sources::Model>,
    )> {
        let row = firemage_queries::file_asset(self.host.db(), owner, id).await?;
        if expected_sha256.is_some_and(|sha256| sha256 != row.sha256) {
            return Err(
                anyhow::Error::new(firemage_queries::CatalogRevisionConflict)
                    .context("asset changed since it was opened; reload before saving"),
            );
        }
        let previous_source = firemage_queries::resource_source(
            self.host.db(),
            firemage_wire::ResourceSourceKind::FileAsset,
            id,
        )
        .await?;
        if previous_source.is_some() {
            self.ensure_asset_source_removable(owner, id).await?;
        }
        Ok((row, previous_source))
    }
}
