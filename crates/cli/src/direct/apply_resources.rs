//! Idempotent upserts for the catalog sections of a manifest.
use crate::backend::Backend;
use anyhow::Context;
use firemage_manifest::Resolved;
use firemage_wire::{
    EgressPolicyInput, FileAssetImport, FileAssetUpload, KernelAlias, KernelImport,
};
use std::collections::BTreeMap;

pub(super) async fn secrets(backend: &Backend, resolved: &Resolved) -> anyhow::Result<()> {
    for secret in &resolved.secrets {
        let value = std::env::var(&secret.env).with_context(|| {
            format!(
                "secret {} needs environment variable {}",
                secret.name, secret.env
            )
        })?;
        backend.put_secret(&secret.name, value).await?;
    }
    Ok(())
}
/// Kernels are immutable by name: an existing name is kept and only its alias is aligned.
pub(super) async fn kernels(backend: &Backend, resolved: &Resolved) -> anyhow::Result<()> {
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
            let bytes = crate::upload::read(
                &file.resolve(&resolved.base)?,
                firemage_wire::KERNEL_MAX_BYTES,
                false,
            )?;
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
pub(super) async fn assets(backend: &Backend, resolved: &Resolved) -> anyhow::Result<()> {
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
pub(super) async fn proxies(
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
pub(super) async fn policies(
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
