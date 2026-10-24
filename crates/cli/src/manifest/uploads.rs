//! Idempotent upserts for the catalog sections of a manifest, shared by `direct apply`
//! (every section) and `manifest apply` (secrets and file uploads before the post).
use crate::backend::Backend;
use firemage_manifest::{Resolved, Upload};
use firemage_wire::{FileAssetUpload, KERNEL_MAX_BYTES};

/// Every value is read and every env-less name checked before the first write, so a
/// missing variable, file or secret leaves nothing half-updated.
pub(crate) async fn secrets(backend: &Backend, resolved: &Resolved) -> anyhow::Result<()> {
    let mut values = Vec::new();
    let mut existing = Vec::new();
    for secret in &resolved.secrets {
        if secret.source.is_some() {
            continue;
        }
        match secret.value()? {
            Some(value) => values.push((secret.name.as_str(), value)),
            None => existing.push(secret.name.as_str()),
        }
    }
    if !existing.is_empty() {
        let stored = backend.secrets().await?;
        let missing: Vec<String> = existing
            .into_iter()
            .filter(|name| !stored.iter().any(|secret| secret.name == *name))
            .map(|name| format!("{name:?}"))
            .collect();
        anyhow::ensure!(
            missing.is_empty(),
            "secrets without env or file must already exist; missing: {}. Create them with `firemage secret set NAME` or declare env or file",
            missing.join(", ")
        );
    }
    for (name, value) in values {
        backend.put_secret(name, value).await?;
    }
    Ok(())
}
/// Pushes a plan's file-backed entries before an API apply: an existing kernel name is
/// kept (the server aligns its alias), an existing asset alias is replaced in place.
pub(crate) async fn push(backend: &Backend, uploads: &[Upload]) -> anyhow::Result<()> {
    if uploads.is_empty() {
        return Ok(());
    }
    let kernels = backend.kernels().await?;
    let limit = backend.asset_max_bytes().await?;
    for upload in uploads {
        match upload {
            Upload::Kernel { name, alias, path } => {
                if kernels.iter().any(|kernel| &kernel.name == name) {
                    continue;
                }
                let bytes = crate::upload::read(path, KERNEL_MAX_BYTES, false)?;
                backend.upload_kernel(name, alias, bytes).await?;
                eprintln!("uploaded kernel {name}");
            }
            Upload::Asset {
                alias,
                filename,
                path,
            } => {
                let bytes = crate::upload::read(path, limit, true)?;
                let input = FileAssetUpload {
                    alias: alias.clone(),
                    filename: filename.clone(),
                };
                crate::upsert::asset(backend, input, bytes).await?;
                eprintln!("uploaded asset {alias}");
            }
        }
    }
    Ok(())
}
