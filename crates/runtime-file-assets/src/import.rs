use crate::FileAssets;
use anyhow::Context;
use firemage_wire::{FileAsset, FileAssetImport};
use sha2::{Digest, Sha256};
use std::{collections::HashSet, io::Read};

impl FileAssets<'_> {
    pub(super) async fn import_file_asset_owned(
        &self,
        owner: &str,
        input: FileAssetImport,
    ) -> anyhow::Result<FileAsset> {
        input.validate()?;
        firemage_errors::ensure_valid!(
            input.connection.is_some(),
            "import connection must explicitly select Direct or an owned proxy"
        );
        firemage_queries::user(self.host.db(), owner).await?;
        {
            let _guard = self.host.lock("file-assets").await;
            self.ensure_asset_alias_available(owner, &input.alias, None)
                .await?;
        }
        let catalog = self.file_catalog()?;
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
                (Some(client), Some(credentials), Some(publication))
            }
            None => (None, None, None),
        };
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
        self.ensure_asset_alias_available(owner, &input.alias, None)
            .await?;
        if let Some(client) = &client {
            client.ensure_authorized().await?;
        }
        let id = uuid::Uuid::new_v4().to_string();
        let row = firemage_orm::file_assets::Model {
            id: id.clone(),
            owner_id: owner.into(),
            alias: input.alias,
            filename: input.filename,
            storage_name: None,
            size_bytes: downloaded.size_bytes as i64,
            sha256: downloaded.sha256,
            created_at: firemage_queries::now(),
            updated_at: firemage_queries::now(),
        };
        let publication_journal = firemage_runtime_catalog::Publication::begin(
            self.host,
            firemage_runtime_catalog::Catalog::Assets,
            vec![id.clone()],
        )?;
        let name = id.clone();
        firemage_runtime_host::spawn_blocking_operation(move || {
            catalog.publish(&name, downloaded.file)
        })
        .await??;
        let recorded = firemage_queries::insert_file_asset_with_source(
            self.host.db(),
            row,
            source.as_ref(),
            publication.as_ref(),
        )
        .await;
        publication_journal.cleanup(self.host).await;
        recorded?;
        self.file_asset(owner, &id).await
    }

    pub async fn refresh_file_assets(&self, owner: &str) -> anyhow::Result<Vec<FileAsset>> {
        let _guard = self.host.lock("file-assets").await;
        // Only administrators adopt server-added files; existing ownership is preserved.
        if firemage_queries::user(self.host.db(), owner).await?.admin {
            self.discover_file_assets(owner).await?;
        }
        self.file_assets(owner).await
    }

    pub(super) async fn discover_file_assets(&self, owner: &str) -> anyhow::Result<()> {
        let catalog = self.file_catalog()?;
        let known: HashSet<_> = firemage_queries::all_file_asset_storage_names(self.host.db())
            .await?
            .into_iter()
            .collect();
        let mut aliases: HashSet<_> = firemage_queries::file_assets(self.host.db(), owner)
            .await?
            .into_iter()
            .map(|row| row.alias)
            .collect();
        for entry in catalog.list()? {
            // UUID storage names belong to uploads, including interrupted writes without metadata.
            if known.contains(&entry.name) || firemage_wire::ensure_asset_id(&entry.name).is_ok() {
                continue;
            }
            let file = catalog.file(&entry.name)?;
            let maximum = self.host.config().asset_max_bytes();
            let (size, hash) =
                firemage_runtime_host::spawn_blocking_operation(move || fingerprint(file, maximum))
                    .await??;
            let alias = firemage_runtime_catalog::available_alias(&entry.name, &aliases);
            let row = firemage_orm::file_assets::Model {
                id: uuid::Uuid::new_v4().to_string(),
                owner_id: owner.into(),
                alias: alias.clone(),
                filename: entry.name.clone(),
                storage_name: Some(entry.name),
                size_bytes: size as i64,
                sha256: hash,
                created_at: firemage_queries::now(),
                updated_at: firemage_queries::now(),
            };
            firemage_queries::insert_file_asset(self.host.db(), row).await?;
            aliases.insert(alias);
        }
        Ok(())
    }
}

fn fingerprint(mut file: std::fs::File, maximum: u64) -> anyhow::Result<(u64, String)> {
    let before = file.metadata()?;
    let mut hash = Sha256::new();
    let mut size = 0u64;
    let mut buffer = [0u8; 65536];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        size += count as u64;
        firemage_errors::ensure_valid!(size <= maximum, "asset exceeds {maximum} bytes");
        hash.update(&buffer[..count]);
    }
    let after = file.metadata()?;
    firemage_errors::ensure_state!(
        before.len() == size && after.len() == size && before.modified()? == after.modified()?,
        "server-added asset changed while being read; retry after the copy finishes"
    );
    Ok((size, hex::encode(hash.finalize())))
}
