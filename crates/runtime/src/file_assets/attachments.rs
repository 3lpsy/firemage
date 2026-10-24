use crate::Runtime;
use anyhow::Context;
use base64::Engine;
use firemage_wire::{BootFile, FileEncoding, VmSpec};

impl Runtime {
    /// Metadata checks of attachments and the userdata asset: owner-scoped rows, stored files
    /// and the seed total. Contents are read only under the file-assets lock.
    pub(crate) async fn validate_asset_attachments(
        &self,
        owner: &str,
        spec: &VmSpec,
    ) -> anyhow::Result<()> {
        let mut total = 0u64;
        let sources = self.asset_source_metadata(owner).await?;
        for attachment in &spec.attachments {
            attachment.validate()?;
            let row = self.stored_asset(owner, &attachment.asset_id).await?;
            if sources
                .get(&attachment.asset_id)
                .is_some_and(|source| source.0 == firemage_wire::AssetSourceKind::Git)
                || attachment.install == firemage_wire::AssetInstallPolicy::Once
            {
                let path = std::path::Path::new(attachment.destination.trim_start_matches('/'));
                for reserved in [
                    "dev",
                    "proc",
                    "sys",
                    "firemage",
                    "run/firemage-control",
                    "run/firemage-mounts",
                    "var/lib/firemage/asset-installs",
                ] {
                    let reserved = std::path::Path::new(reserved);
                    anyhow::ensure!(
                        !path.starts_with(reserved) && !reserved.starts_with(path),
                        "asset destination overlaps reserved guest state"
                    );
                }
            }
            anyhow::ensure!(
                attachment.refresh.is_cached() || sources.contains_key(&attachment.asset_id),
                "attachment refresh requires a remote asset source"
            );
            total = total
                .checked_add(row.size_bytes as u64)
                .context("combined guest boot inputs are too large")?;
        }
        if let Some(id) = &spec.userdata_asset {
            self.ensure_file_asset(owner, id).await?;
            anyhow::ensure!(
                spec.userdata_asset_refresh.is_cached() || sources.contains_key(id),
                "userdata refresh requires a remote asset source"
            );
            let row = self.stored_asset(owner, id).await?;
            super::userdata::ensure_userdata_size(&row)?;
            total = total
                .checked_add(row.size_bytes as u64)
                .context("combined guest boot inputs are too large")?;
        }
        for file in &spec.files {
            total = total
                .checked_add(match file.encoding {
                    FileEncoding::Utf8 => file.content.len() as u64,
                    FileEncoding::Base64 => (file.content.len() as u64).div_ceil(4) * 3,
                })
                .context("combined guest boot inputs are too large")?;
        }
        total = total
            .checked_add(
                spec.userdata
                    .as_ref()
                    .map_or(0, |script| script.len() as u64),
            )
            .context("combined guest boot inputs are too large")?;
        anyhow::ensure!(
            total <= self.config.seed_max_bytes(),
            "combined guest boot inputs exceed {} bytes",
            self.config.seed_max_bytes()
        );
        Ok(())
    }
    /// Attachment boot files and the userdata asset's script, read under one catalog lock.
    pub(crate) async fn attachment_files(
        &self,
        owner: &str,
        spec: &VmSpec,
    ) -> anyhow::Result<(Vec<BootFile>, Option<String>)> {
        let _guard = self.lock("file-assets").await;
        self.validate_asset_attachments(owner, spec).await?;
        let mut files = Vec::new();
        let sources = self.asset_source_metadata(owner).await?;
        let mut manifest = firemage_asset_install::AssetInstallManifest {
            version: 1,
            maximum_bytes: self.config.seed_max_bytes(),
            entries: Vec::new(),
        };
        for (index, attachment) in spec.attachments.iter().enumerate() {
            let is_git = sources
                .get(&attachment.asset_id)
                .is_some_and(|source| source.0 == firemage_wire::AssetSourceKind::Git);
            let install_helper =
                is_git || attachment.install == firemage_wire::AssetInstallPolicy::Once;
            let bytes = self
                .file_asset_content_locked(owner, &attachment.asset_id)
                .await?;
            let path = format!("firemage/attachments/{index}-{}", attachment.asset_id);
            if install_helper {
                let entry = firemage_asset_install::AssetInstallEntry {
                    attachment_id: attachment
                        .attachment_id
                        .clone()
                        .context("asset attachment identity missing; save the VM configuration")?,
                    asset_id: attachment.asset_id.clone(),
                    source: path.clone(),
                    destination: attachment.destination.clone(),
                    kind: if is_git {
                        firemage_asset_install::AssetInstallKind::Git
                    } else {
                        firemage_asset_install::AssetInstallKind::File
                    },
                    install: if attachment.install == firemage_wire::AssetInstallPolicy::Once {
                        firemage_asset_install::AssetInstallPolicy::Once
                    } else {
                        firemage_asset_install::AssetInstallPolicy::EveryStart
                    },
                    directory_mode: if attachment.directory_mode
                        == firemage_wire::AssetDirectoryMode::Replace
                    {
                        firemage_asset_install::AssetDirectoryMode::Replace
                    } else {
                        firemage_asset_install::AssetDirectoryMode::Overlay
                    },
                    uid: attachment.uid,
                    gid: attachment.gid,
                    mode: attachment.mode,
                };
                entry.validate()?;
                manifest.entries.push(entry);
            }
            files.push(BootFile {
                path,
                content: base64::engine::general_purpose::STANDARD.encode(bytes),
                encoding: FileEncoding::Base64,
                destination: (!install_helper).then(|| attachment.destination.clone()),
                uid: attachment.uid,
                gid: attachment.gid,
                mode: attachment.mode,
            });
        }
        if !manifest.entries.is_empty() {
            manifest.validate()?;
            files.push(BootFile {
                path: "firemage/assets.json".into(),
                content: serde_json::to_string(&manifest)?,
                encoding: FileEncoding::Utf8,
                destination: None,
                uid: 0,
                gid: 0,
                mode: 0o600,
            });
        }
        Ok((files, self.userdata_text_locked(owner, spec).await?))
    }
    async fn stored_asset(
        &self,
        owner: &str,
        id: &str,
    ) -> anyhow::Result<firemage_orm::file_assets::Model> {
        let row = firemage_queries::file_asset(&self.db, owner, id).await?;
        self.file_catalog()?
            .file(row.storage_name.as_deref().unwrap_or(&row.id))?;
        Ok(row)
    }
}
