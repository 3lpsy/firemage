use crate::App;
use firemage_manifest_bundle::{BundleUpload, UploadTarget};
use firemage_wire::{AppliedAction, FileAssetReplace, FileAssetUpload, ManifestPending};

/// The action storing each upload would take, by index into the rendered uploads: an asset
/// whose bytes or filename differ is replaced; a kernel, immutable by name, only when absent.
pub(super) async fn changes(
    app: &App,
    owner: &str,
    uploads: &[BundleUpload],
) -> anyhow::Result<Vec<AppliedAction>> {
    let assets = firemage_queries::file_assets(&app.runtime.db, owner).await?;
    let kernels = app.runtime.kernels().await?;
    Ok(uploads
        .iter()
        .map(|upload| match &upload.target {
            UploadTarget::Asset { alias, filename } => {
                match assets.iter().find(|row| row.alias == *alias) {
                    None => AppliedAction::Created,
                    Some(row)
                        if row.sha256.eq_ignore_ascii_case(&upload.sha256)
                            && row.filename == *filename =>
                    {
                        AppliedAction::Unchanged
                    }
                    Some(_) => AppliedAction::Updated,
                }
            }
            UploadTarget::Kernel { name, .. } => {
                if kernels.iter().any(|kernel| kernel.name == *name) {
                    AppliedAction::Unchanged
                } else {
                    AppliedAction::Created
                }
            }
        })
        .collect())
}

/// The uploads not stored yet, counted as present by preflight.
pub(super) fn pending(uploads: &[BundleUpload], changes: &[AppliedAction]) -> ManifestPending {
    let mut pending = ManifestPending::default();
    for (upload, action) in uploads.iter().zip(changes) {
        if *action != AppliedAction::Created {
            continue;
        }
        match &upload.target {
            UploadTarget::Asset { alias, .. } => pending.assets.insert(alias.clone()),
            UploadTarget::Kernel { name, .. } => pending.kernels.insert(name.clone()),
        };
    }
    pending
}

/// Stores every changed upload; an existing asset keeps its id so attached VMs keep working.
pub(super) async fn store(
    app: &App,
    owner: &str,
    uploads: &[BundleUpload],
    changes: &[AppliedAction],
) -> anyhow::Result<()> {
    for (upload, action) in uploads.iter().zip(changes) {
        let bytes = upload.bytes.clone();
        match (&upload.target, action) {
            (_, AppliedAction::Unchanged | AppliedAction::Pending) => {}
            (UploadTarget::Kernel { name, alias }, _) => {
                app.runtime.upload_kernel(name, alias, bytes).await?;
            }
            (UploadTarget::Asset { alias, filename }, AppliedAction::Created) => {
                let input = FileAssetUpload {
                    alias: alias.clone(),
                    filename: filename.clone(),
                };
                app.runtime
                    .assets()
                    .upload_file_asset(owner, input, bytes)
                    .await?;
            }
            (UploadTarget::Asset { alias, filename }, AppliedAction::Updated) => {
                let assets = firemage_queries::file_assets(&app.runtime.db, owner).await?;
                let current = assets
                    .iter()
                    .find(|row| row.alias == *alias)
                    .ok_or_else(|| firemage_errors::conflict!("asset {alias:?} disappeared"))?;
                let input = FileAssetReplace {
                    filename: Some(filename.clone()),
                };
                app.runtime
                    .assets()
                    .replace_file_asset(owner, &current.id, input, bytes)
                    .await?;
            }
        }
    }
    Ok(())
}
