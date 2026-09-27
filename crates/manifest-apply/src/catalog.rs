use crate::error::{Failure, at};
use anyhow::Context;
use firemage_runtime::Runtime;
use firemage_wire::{
    AppliedAction, AppliedResource, FileAssetImport, KernelAlias, KernelImport, ManifestApplied,
    ManifestDocument,
};

/// Kernels are immutable by name: an existing one only has its alias aligned; an absent one
/// is imported from `url`. Kernels are global, so no owner is involved.
pub(crate) async fn kernels(
    runtime: &Runtime,
    document: &ManifestDocument,
    applied: &mut ManifestApplied,
) -> Result<(), Failure> {
    let existing = runtime.kernels().await?;
    for kernel in &document.kernels {
        let key = kernel.name.as_str();
        let action = match existing.iter().find(|k| k.name == kernel.name) {
            Some(current) if current.alias.as_deref() == Some(kernel.alias.as_str()) => {
                AppliedAction::Unchanged
            }
            Some(_) => {
                let alias = KernelAlias {
                    alias: Some(kernel.alias.clone()),
                };
                runtime.alias_kernel(key, &alias).await.map_err(at(key))?;
                AppliedAction::Updated
            }
            None => {
                let url = kernel.url.clone().ok_or_else(|| {
                    anyhow::Error::new(firemage_queries::NotFound("kernel"))
                        .context(format!("kernel {key:?} not found"))
                });
                let input = KernelImport {
                    name: kernel.name.clone(),
                    alias: kernel.alias.clone(),
                    url: url.map_err(at(key))?,
                    sha256: kernel.sha256.clone().unwrap_or_default(),
                };
                runtime.import_kernel(&input).await.map_err(at(key))?;
                AppliedAction::Created
            }
        };
        applied
            .kernels
            .push(AppliedResource::new(key, None, action));
    }
    Ok(())
}

/// An existing alias is left untouched (the client replaces bytes before posting); an
/// absent one is imported from `url`.
pub(crate) async fn assets(
    runtime: &Runtime,
    owner: &str,
    document: &ManifestDocument,
    applied: &mut ManifestApplied,
) -> Result<(), Failure> {
    let existing = firemage_queries::file_assets(&runtime.db, owner).await?;
    for asset in &document.assets {
        let key = asset.alias.as_str();
        let (id, action) = match existing.iter().find(|a| a.alias == asset.alias) {
            Some(current) => (current.id.clone(), AppliedAction::Unchanged),
            None => {
                let import = || {
                    Ok::<_, anyhow::Error>(FileAssetImport {
                        alias: asset.alias.clone(),
                        filename: asset
                            .filename
                            .clone()
                            .with_context(|| format!("asset {key:?}: url needs a filename"))?,
                        url: asset.url.clone().ok_or_else(|| {
                            anyhow::Error::new(firemage_queries::NotFound("asset"))
                                .context(format!("asset {key:?} not found"))
                        })?,
                        sha256: asset.sha256.clone(),
                    })
                };
                let created = runtime
                    .import_file_asset(owner, import().map_err(at(key))?)
                    .await
                    .map_err(at(key))?;
                (created.id, AppliedAction::Created)
            }
        };
        applied
            .assets
            .push(AppliedResource::new(key, Some(id), action));
    }
    Ok(())
}
