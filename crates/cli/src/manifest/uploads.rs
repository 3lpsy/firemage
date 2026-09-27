//! Idempotent upserts for the catalog sections of a manifest, shared by `direct apply`
//! (every section) and `manifest apply` (secrets and file uploads before the post).
use crate::backend::Backend;
use anyhow::Context;
use firemage_manifest::{Resolved, Upload};
use firemage_wire::{
    EgressPolicyInput, FileAssetImport, FileAssetUpload, KERNEL_MAX_BYTES, KernelAlias,
    KernelImport,
};
use std::collections::BTreeMap;

/// Every environment variable is read before the first push, so a missing one fails
/// without leaving some secrets updated and others stale.
pub(crate) async fn secrets(backend: &Backend, resolved: &Resolved) -> anyhow::Result<()> {
    let values = resolved
        .secrets
        .iter()
        .map(|secret| {
            let value = std::env::var(&secret.env).with_context(|| {
                format!(
                    "secret {} needs environment variable {}",
                    secret.name, secret.env
                )
            })?;
            Ok((secret.name.as_str(), value))
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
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
/// Kernels are immutable by name: an existing name is kept and only its alias is aligned.
pub(crate) async fn kernels(backend: &Backend, resolved: &Resolved) -> anyhow::Result<()> {
    let existing = backend.kernels().await?;
    for kernel in &resolved.kernels {
        if let Some(current) = existing.iter().find(|k| k.name == kernel.name) {
            if current.alias.as_deref() != Some(&kernel.alias) {
                backend
                    .alias_kernel(
                        &kernel.name,
                        KernelAlias {
                            alias: Some(kernel.alias.clone()),
                        },
                    )
                    .await?;
            }
        } else if let Some(file) = &kernel.file {
            let bytes =
                crate::upload::read(&file.resolve(&resolved.base)?, KERNEL_MAX_BYTES, false)?;
            backend
                .upload_kernel(&kernel.name, &kernel.alias, bytes)
                .await?;
        } else {
            backend
                .import_kernel(KernelImport {
                    name: kernel.name.clone(),
                    alias: kernel.alias.clone(),
                    url: kernel.url.clone().unwrap_or_default(),
                    sha256: kernel.sha256.clone().unwrap_or_default(),
                })
                .await?;
        }
    }
    Ok(())
}
/// An existing alias gets its bytes replaced from `file`; URL imports are one-time.
pub(crate) async fn assets(backend: &Backend, resolved: &Resolved) -> anyhow::Result<()> {
    let existing = backend.file_assets().await?;
    let limit = backend.asset_max_bytes().await?;
    for asset in &resolved.assets {
        let current = existing.iter().find(|a| a.alias == asset.alias);
        match (&asset.file, current) {
            (Some(file), _) => {
                let bytes = crate::upload::read(&file.resolve(&resolved.base)?, limit, true)?;
                crate::upsert::asset(
                    backend,
                    FileAssetUpload {
                        alias: asset.alias.clone(),
                        filename: asset.filename.clone(),
                    },
                    bytes,
                )
                .await?;
            }
            (None, Some(_)) => {}
            (None, None) => {
                backend
                    .import_file_asset(FileAssetImport {
                        alias: asset.alias.clone(),
                        filename: asset.filename.clone(),
                        url: asset.url.clone().unwrap_or_default(),
                        sha256: asset.sha256.clone(),
                    })
                    .await?;
            }
        }
    }
    Ok(())
}
pub(crate) async fn proxies(
    backend: &Backend,
    resolved: &Resolved,
) -> anyhow::Result<BTreeMap<String, String>> {
    let mut ids = BTreeMap::new();
    let existing = backend.catalog_proxies().await?;
    for proxy in &resolved.upstream_proxies {
        let view = crate::upsert::proxy(backend, proxy.clone()).await?;
        ids.insert(proxy.alias.clone(), view.id);
    }
    for proxy in existing {
        ids.entry(proxy.input.alias).or_insert(proxy.id);
    }
    Ok(ids)
}
pub(crate) async fn policies(
    backend: &Backend,
    resolved: &Resolved,
    proxies: &BTreeMap<String, String>,
) -> anyhow::Result<()> {
    for policy in &resolved.egress {
        let upstream_proxy_id = match &policy.upstream_proxy {
            Some(alias) => Some(
                proxies
                    .get(alias)
                    .with_context(|| format!("upstream proxy {alias:?} not found"))?
                    .clone(),
            ),
            None => None,
        };
        let input = EgressPolicyInput {
            alias: policy.alias.clone(),
            policy: policy.policy.clone(),
            upstream_proxy_id,
        };
        crate::upsert::policy(backend, input).await?;
    }
    Ok(())
}
