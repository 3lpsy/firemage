use crate::Runtime;
use anyhow::Context;
use firemage_wire::{FileAsset, FileAssetImport, FileAssetReplace};
use sha2::{Digest, Sha256};

impl Runtime {
    // Swap an asset's bytes under the catalog lock; see `swap_content` for the commit order.
    // Running guests keep the seed they booted with; the next prepare copies the new bytes.
    pub async fn replace_file_asset(
        &self,
        owner: &str,
        id: &str,
        input: FileAssetReplace,
        bytes: impl AsRef<[u8]> + Send + 'static,
    ) -> anyhow::Result<FileAsset> {
        self.replace_file_asset_if_match(owner, id, input, bytes, None)
            .await
    }

    // `expected_sha256` is checked against the row under the lock, before any bytes are staged.
    pub(super) async fn replace_file_asset_if_match_owned(
        &self,
        owner: &str,
        id: &str,
        input: FileAssetReplace,
        bytes: impl AsRef<[u8]> + Send + 'static,
        expected_sha256: Option<&str>,
    ) -> anyhow::Result<FileAsset> {
        input.validate()?;
        self.ensure_file_asset(owner, id).await?;
        let maximum = self.config.asset_max_bytes();
        anyhow::ensure!(
            bytes.as_ref().len() as u64 <= maximum,
            "asset exceeds {maximum} bytes"
        );
        let _guard = self.lock("file-assets").await;
        let row = firemage_queries::file_asset(&self.db, owner, id).await?;
        if expected_sha256.is_some_and(|sha256| sha256 != row.sha256) {
            return Err(
                anyhow::Error::new(firemage_queries::CatalogRevisionConflict)
                    .context("asset changed since it was opened; reload before saving"),
            );
        }
        let previous_source = firemage_queries::resource_source(
            &self.db,
            firemage_wire::ResourceSourceKind::FileAsset,
            id,
        )
        .await?;
        if previous_source.is_some() {
            self.ensure_asset_source_removable(owner, id).await?;
        }
        let size_bytes = bytes.as_ref().len() as i64;
        let catalog = self.file_catalog()?;
        let (catalog, staged, sha256) = crate::spawn_blocking_operation(move || {
            let mut file = catalog.temporary()?;
            std::io::Write::write_all(&mut file, bytes.as_ref())?;
            anyhow::Ok((catalog, file, hex::encode(Sha256::digest(bytes.as_ref()))))
        })
        .await??;
        let content = Content {
            client: None,
            cancellation: None,
            host_keys: None,
            authorization: None,
            source: None,
            expected_source: previous_source.as_ref(),
            filename: input.filename.as_deref(),
            size_bytes,
            sha256: &sha256,
        };
        self.swap_content(owner, row, (catalog, staged), content)
            .await
    }

    // Import-over: download and verify like `import_file_asset`, then swap the bytes in place.
    // The alias must match (renames go through `alias_file_asset`); a recorded `sha256` equal
    // to the requested one skips the download only when source, route and filename also match.
    pub(super) async fn replace_file_asset_from_url_owned(
        &self,
        owner: &str,
        id: &str,
        input: FileAssetImport,
    ) -> anyhow::Result<FileAsset> {
        input.validate()?;
        self.ensure_file_asset(owner, id).await?;
        anyhow::ensure!(
            input.connection.is_some(),
            "import connection must explicitly select Direct or an owned proxy"
        );
        let (before, revision) = {
            let _guard = self.lock("file-assets").await;
            let row = self.ensure_import_target(owner, id, &input.alias).await?;
            let revision = std::sync::Arc::new(
                crate::resource_revision::CatalogResourceRevision::capture(
                    self,
                    firemage_wire::ResourceSourceKind::FileAsset,
                    id,
                )
                .await?,
            );
            (row, revision)
        };
        let source =
            input
                .connection
                .clone()
                .map(|connection| firemage_wire::RemoteResourceSource {
                    auth: input.auth.clone(),
                    git: None,
                    resolved_commit: None,
                    url: input.url.clone(),
                    sha256: input.sha256.clone(),
                    connection,
                });
        let (client, credentials, publication) = match &source {
            Some(source) => {
                let (client, credentials, publication) = self
                    .resource_client_captured(
                        owner,
                        &source.connection,
                        None,
                        None,
                        &source.auth.secret_names(),
                    )
                    .await?;
                (
                    Some(client.with_authorizer(revision.clone())),
                    Some(credentials),
                    Some(publication),
                )
            }
            None => (None, None, None),
        };
        // A hash shortcut must preserve the requested source settings and display filename.
        let same_source = match (revision.expected(), source.as_ref()) {
            (Some(previous), Some(source)) => {
                serde_json::from_str::<firemage_wire::RemoteResourceSource>(&previous.source)?
                    == *source
            }
            (None, None) => true,
            _ => false,
        };
        if same_source
            && input.filename == before.filename
            && input.sha256.as_deref() == Some(before.sha256.as_str())
        {
            let _guard = self.lock("file-assets").await;
            let current = self.ensure_import_target(owner, id, &input.alias).await?;
            anyhow::ensure!(current == before, "asset changed during import");
            if let Some(client) = &client {
                client.ensure_authorized().await?;
            }
            return self.file_asset(owner, id).await;
        }
        let catalog = self.file_catalog()?;
        let auth = firemage_asset_http::AssetRequestAuth::new(
            &input.url,
            input.auth.clone(),
            credentials.context("missing source credentials")?,
        )?;
        let downloaded = catalog
            .download_authenticated(
                &input.url,
                input.sha256.as_deref(),
                client.as_ref().context("missing source route")?,
                Some(&auth),
            )
            .await?;
        let _guard = self.lock("file-assets").await;
        let row = self.ensure_import_target(owner, id, &input.alias).await?;
        anyhow::ensure!(row == before, "asset changed during import");
        if let Some(client) = &client {
            client.ensure_authorized().await?;
        }
        let content = Content {
            client: None,
            cancellation: None,
            host_keys: None,
            authorization: publication.as_ref(),
            source: source.as_ref(),
            expected_source: revision.expected(),
            filename: Some(&input.filename),
            size_bytes: downloaded.size_bytes as i64,
            sha256: &downloaded.sha256,
        };
        self.swap_content(owner, row, (catalog, downloaded.file), content)
            .await
    }

    // Callers hold the file-assets lock. The alias check keeps import-over from renaming.
    async fn ensure_import_target(
        &self,
        owner: &str,
        id: &str,
        alias: &str,
    ) -> anyhow::Result<firemage_orm::file_assets::Model> {
        let row = firemage_queries::file_asset(&self.db, owner, id).await?;
        anyhow::ensure!(
            row.alias == alias,
            "asset alias does not match; rename it with the alias route first"
        );
        Ok(row)
    }

    // Callers hold the file-assets lock and stage bytes in `catalog`, whose fd names the temp.
    // They land under a fresh storage name and one row update switches name and digest together.
    pub(super) async fn swap_content(
        &self,
        owner: &str,
        row: firemage_orm::file_assets::Model,
        (catalog, staged): (firemage_catalog_files::Directory, tempfile::NamedTempFile),
        content: Content<'_>,
    ) -> anyhow::Result<FileAsset> {
        self.ensure_userdata_replacement(owner, &row.id, &staged, content.size_bytes)
            .await?;
        let name = uuid::Uuid::new_v4().to_string();
        let publication = crate::catalog_publication::Publication::begin(
            self,
            crate::catalog_publication::Catalog::Assets,
            vec![
                name.clone(),
                row.storage_name.clone().unwrap_or_else(|| row.id.clone()),
            ],
        )?;
        let published = name.clone();
        let recorded = async {
            crate::spawn_blocking_operation(move || catalog.publish(&published, staged)).await??;
            if let Some(client) = content.client {
                client.ensure_authorized().await?;
            }
            let active = || {
                content
                    .cancellation
                    .is_none_or(|token| !token.is_cancelled())
            };
            firemage_queries::replace_file_asset(
                &self.db,
                owner,
                &row.id,
                firemage_queries::ReplacedContent {
                    is_active: Some(&active),
                    host_keys: content.host_keys,
                    authorization: content.authorization,
                    source: content.source,
                    expected_source: content.expected_source,
                    filename: content.filename,
                    storage_name: &name,
                    size_bytes: content.size_bytes,
                    sha256: content.sha256,
                    updated_at: firemage_queries::now(),
                },
            )
            .await
        }
        .await;
        publication.cleanup(self).await;
        recorded?;
        self.file_asset(owner, &row.id).await
    }
}

pub(super) struct Content<'a> {
    pub(super) client: Option<&'a firemage_outbound::RoutedClient>,
    pub(super) cancellation: Option<&'a tokio_util::sync::CancellationToken>,
    pub(super) host_keys: Option<&'a [firemage_orm::asset_host_keys::Model]>,
    pub(super) authorization: Option<&'a firemage_queries::ResourceAuthorization>,
    pub(super) source: Option<&'a firemage_wire::RemoteResourceSource>,
    pub(super) expected_source: Option<&'a firemage_orm::resource_sources::Model>,
    pub(super) filename: Option<&'a str>,
    pub(super) size_bytes: i64,
    pub(super) sha256: &'a str,
}
