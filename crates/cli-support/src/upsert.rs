//! Create-or-replace by name or alias, shared by the `--replace` verbs and `direct apply`.
use crate::backend::Backend;
use firemage_wire::{
    CatalogEgressPolicy, CatalogUpstreamProxy, EgressPolicyInput, EgressPolicyUpdate, FileAsset,
    FileAssetImport, FileAssetReplace, FileAssetUpload, Network, NetworkSpec, UpstreamProxyInput,
    UpstreamProxyUpdate, Vm,
};

/// An existing network of that name is updated (renames excluded), otherwise created.
pub async fn network(backend: &Backend, spec: NetworkSpec) -> anyhow::Result<Network> {
    match backend.network(&spec.name).await {
        Ok(_) => backend.update_network(&spec.name.clone(), spec).await,
        Err(_) => backend.create_network(spec).await,
    }
}

/// Matches on alias and carries the current revision into the update.
pub async fn proxy(
    backend: &Backend,
    input: UpstreamProxyInput,
) -> anyhow::Result<CatalogUpstreamProxy> {
    let existing = backend.catalog_proxies().await?;
    match existing.iter().find(|p| p.input.alias == input.alias) {
        Some(current) => {
            backend
                .update_upstream_proxy(
                    &current.id,
                    UpstreamProxyUpdate {
                        revision: current.revision,
                        input,
                    },
                )
                .await
        }
        None => backend.create_upstream_proxy(input).await,
    }
}

pub async fn policy(
    backend: &Backend,
    input: EgressPolicyInput,
) -> anyhow::Result<CatalogEgressPolicy> {
    let existing = backend.catalog_policies().await?;
    match existing.iter().find(|p| p.input.alias == input.alias) {
        Some(current) => {
            backend
                .update_egress_policy(
                    &current.id,
                    EgressPolicyUpdate {
                        revision: current.revision,
                        input,
                    },
                )
                .await
        }
        None => backend.create_egress_policy(input).await,
    }
}

/// An existing alias gets its bytes replaced in place, so attached VMs keep working.
pub async fn asset(
    backend: &Backend,
    input: FileAssetUpload,
    bytes: Vec<u8>,
) -> anyhow::Result<FileAsset> {
    let existing = backend.file_assets().await?;
    match existing.iter().find(|a| a.alias == input.alias) {
        Some(current) => {
            backend
                .replace_file_asset(
                    &current.id,
                    FileAssetReplace {
                        filename: Some(input.filename),
                    },
                    bytes,
                )
                .await
        }
        None => backend.upload_file_asset(input, bytes).await,
    }
}

/// An existing alias is replaced from the URL (the server skips the download when the
/// recorded sha256 already matches), otherwise the asset is imported.
pub async fn asset_import(backend: &Backend, input: FileAssetImport) -> anyhow::Result<FileAsset> {
    let existing = backend.file_assets().await?;
    match existing.iter().find(|a| a.alias == input.alias) {
        Some(current) => backend.replace_file_asset_import(&current.id, input).await,
        None => backend.import_file_asset(input).await,
    }
}

/// One VM per name: an existing one is replaced through the runtime's edit rules and keeps
/// its id, address and run history; otherwise the document is imported as a new VM.
/// `rebuild` rebuilds an existing VM's root disk when the document names a different image.
pub async fn vm_document(
    backend: &Backend,
    toml: String,
    name: Option<String>,
    rebuild: bool,
) -> anyhow::Result<Vm> {
    let name = match name {
        Some(name) => name,
        None => firemage_runtime::parse_vm_config(&toml)?.vm.name,
    };
    let matches: Vec<_> = backend
        .vms()
        .await?
        .into_iter()
        .filter(|vm| vm.spec.name == name)
        .collect();
    anyhow::ensure!(
        matches.len() <= 1,
        "ambiguous VM name {name:?}: {} VMs share it",
        matches.len()
    );
    match matches.first() {
        Some(existing) => backend.import_vm_over(&existing.id, toml, rebuild).await,
        None => backend.import_vm(toml, Some(name)).await,
    }
}
