use crate::error::{Failure, at};
use firemage_errors::ExpectedContext;
use firemage_runtime::Runtime;
use firemage_wire::{
    AppliedAction, AppliedResource, FileAssetGitImport, FileAssetImport, FileAssetSourceUpdate,
    ManifestApplied, ManifestDocument, RemoteResourceSource, ResourceSourceKind,
};

// Apply compares retained source settings; floating sources refresh through attachment policy.
pub(crate) async fn assets(
    runtime: &Runtime,
    owner: &str,
    document: &ManifestDocument,
    applied: &mut ManifestApplied,
    mode: crate::Mode<'_>,
) -> Result<(), Failure> {
    let existing = firemage_queries::file_assets(&runtime.db, owner).await?;
    for original in &document.assets {
        let mut asset = original.clone();
        crate::catalog::resolve_connection(runtime, owner, &mut asset.connection).await?;
        let key = asset.alias.as_str();
        let previous = existing.iter().find(|row| row.alias == asset.alias);
        let Some(url) = &asset.url else {
            if previous.is_none() && mode.is_pending_asset(key) {
                applied
                    .assets
                    .push(AppliedResource::new(key, None, AppliedAction::Created));
                continue;
            }
            let current = previous
                .ok_or_else(|| anyhow::Error::new(firemage_queries::NotFound("asset")))
                .map_err(at(key))?;
            applied.assets.push(AppliedResource::new(
                key,
                Some(current.id.clone()),
                AppliedAction::Unchanged,
            ));
            continue;
        };
        let url = if asset.git.is_some() {
            firemage_wire::normalize_git_url(url).map_err(at(key))?
        } else {
            url.clone()
        };
        let connection = asset
            .connection
            .clone()
            .context_invalid("remote asset requires an explicit connection")
            .map_err(at(key))?;
        let expected = RemoteResourceSource {
            auth: asset.auth.clone(),
            git: asset.git.clone(),
            resolved_commit: None,
            url: url.clone(),
            sha256: asset.sha256.clone(),
            connection: connection.clone(),
        };
        expected.validate().map_err(at(key))?;
        let import_url = || -> anyhow::Result<FileAssetImport> {
            Ok(FileAssetImport {
                auth: asset.auth.clone(),
                connection: Some(connection.clone()),
                alias: asset.alias.clone(),
                filename: asset
                    .filename
                    .clone()
                    .context_invalid("URL asset needs a filename")?,
                url: url.clone(),
                sha256: asset.sha256.clone(),
            })
        };
        let (id, action) = if let Some(current) = previous {
            let recorded = firemage_queries::resource_source(
                &runtime.db,
                ResourceSourceKind::FileAsset,
                &current.id,
            )
            .await?;
            let source = recorded
                .as_ref()
                .map(|row| -> anyhow::Result<_> {
                    firemage_errors::ensure_valid!(
                        row.owner_id == owner,
                        "asset source belongs to another owner"
                    );
                    let mut source: RemoteResourceSource = serde_json::from_str(&row.source)?;
                    source.resolved_commit = None;
                    Ok(source)
                })
                .transpose()
                .map_err(at(key))?;
            let is_pin_changed = asset
                .sha256
                .as_ref()
                .is_some_and(|pin| !pin.eq_ignore_ascii_case(&current.sha256));
            let is_filename_changed = asset.git.is_none()
                && asset
                    .filename
                    .as_ref()
                    .is_some_and(|name| *name != current.filename);
            if source.as_ref() == Some(&expected) && !is_pin_changed && !is_filename_changed {
                (current.id.clone(), AppliedAction::Unchanged)
            } else if mode.is_plan() {
                (current.id.clone(), AppliedAction::Updated)
            } else {
                if source.as_ref().is_some_and(|source| source.git.is_some()) != asset.git.is_some()
                {
                    return Err(at(key)(firemage_errors::invalid!(
                        "changing between a file and Git source requires a new asset"
                    )));
                }
                if asset.git.is_some() {
                    let row = recorded
                        .context_invalid("Git asset source is missing")
                        .map_err(at(key))?;
                    runtime
                        .assets()
                        .update_file_asset_source(
                            owner,
                            &current.id,
                            FileAssetSourceUpdate {
                                revision: u64::try_from(row.revision)
                                    .map_err(anyhow::Error::from)
                                    .map_err(at(key))?,
                                url: Some(url.clone()),
                                sha256: None,
                                connection,
                                auth: asset.auth.clone(),
                                git: asset.git.clone(),
                                reset_host_key: false,
                            },
                        )
                        .await
                        .map_err(at(key))?;
                } else {
                    runtime
                        .assets()
                        .replace_file_asset_from_url(
                            owner,
                            &current.id,
                            import_url().map_err(at(key))?,
                        )
                        .await
                        .map_err(at(key))?;
                }
                (current.id.clone(), AppliedAction::Updated)
            }
        } else if mode.is_plan() {
            applied
                .assets
                .push(AppliedResource::new(key, None, AppliedAction::Created));
            continue;
        } else {
            let created = if let Some(git) = asset.git.clone() {
                runtime
                    .assets()
                    .import_git_asset(
                        owner,
                        FileAssetGitImport {
                            alias: asset.alias.clone(),
                            url: url.clone(),
                            connection,
                            auth: asset.auth.clone(),
                            git,
                        },
                    )
                    .await
                    .map_err(at(key))?
            } else {
                runtime
                    .assets()
                    .import_file_asset(owner, import_url().map_err(at(key))?)
                    .await
                    .map_err(at(key))?
            };
            (created.id, AppliedAction::Created)
        };
        applied
            .assets
            .push(AppliedResource::new(key, Some(id), action));
    }
    Ok(())
}
