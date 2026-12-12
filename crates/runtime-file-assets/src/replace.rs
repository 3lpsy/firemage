use crate::FileAssets;
use anyhow::Context;
use firemage_wire::{FileAsset, FileAssetImport};

impl FileAssets<'_> {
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
        firemage_errors::ensure_valid!(
            input.connection.is_some(),
            "import connection must explicitly select Direct or an owned proxy"
        );
        let (before, revision) = {
            let _guard = self.host.lock("file-assets").await;
            let row = self.ensure_import_target(owner, id, &input.alias).await?;
            let revision = std::sync::Arc::new(
                firemage_runtime_catalog::CatalogResourceRevision::capture(
                    self.host,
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
                    .host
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
            let _guard = self.host.lock("file-assets").await;
            let current = self.ensure_import_target(owner, id, &input.alias).await?;
            firemage_errors::ensure_state!(current == before, "asset changed during import");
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
        let _guard = self.host.lock("file-assets").await;
        let row = self.ensure_import_target(owner, id, &input.alias).await?;
        firemage_errors::ensure_state!(row == before, "asset changed during import");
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
        let row = firemage_queries::file_asset(self.host.db(), owner, id).await?;
        firemage_errors::ensure_valid!(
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
        let publication = firemage_runtime_catalog::Publication::begin(
            self.host,
            firemage_runtime_catalog::Catalog::Assets,
            vec![
                name.clone(),
                row.storage_name.clone().unwrap_or_else(|| row.id.clone()),
            ],
        )?;
        let published = name.clone();
        let recorded = async {
            firemage_runtime_host::spawn_blocking_operation(move || {
                catalog.publish(&published, staged)
            })
            .await??;
            if let Some(client) = content.client {
                client.ensure_authorized().await?;
            }
            let active = || {
                content
                    .cancellation
                    .is_none_or(|token| !token.is_cancelled())
            };
            firemage_queries::replace_file_asset(
                self.host.db(),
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
        publication.cleanup(self.host).await;
        recorded?;
        self.file_asset(owner, &row.id).await
    }
}

pub struct Content<'a> {
    pub client: Option<&'a firemage_outbound::RoutedClient>,
    pub cancellation: Option<&'a tokio_util::sync::CancellationToken>,
    pub host_keys: Option<&'a [firemage_orm::asset_host_keys::Model]>,
    pub authorization: Option<&'a firemage_queries::ResourceAuthorization>,
    pub source: Option<&'a firemage_wire::RemoteResourceSource>,
    pub expected_source: Option<&'a firemage_orm::resource_sources::Model>,
    pub filename: Option<&'a str>,
    pub size_bytes: i64,
    pub sha256: &'a str,
}
