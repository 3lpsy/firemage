use firemage_runtime::Runtime;
use firemage_wire::{ManifestDocument, ManifestPending};
use std::collections::BTreeSet;

fn missing(kind: &'static str, key: &str) -> anyhow::Error {
    anyhow::Error::new(firemage_queries::NotFound(kind))
        .context(format!("{kind} {key:?} not found"))
}

/// Read-only checks against `owner`'s library before anything is applied: new names follow
/// the alias rule, every reference resolves, kernel aliases are free, network names are not
/// held by another account, and VM names are unique. Reference misses are `NotFound`.
pub async fn preflight(
    runtime: &Runtime,
    owner: &str,
    document: &ManifestDocument,
) -> anyhow::Result<()> {
    preflight_pending(runtime, owner, document, &ManifestPending::default()).await
}

/// `preflight` for a client that writes `pending` secrets and uploads only after it passes:
/// those names count as present, and every other check is unchanged.
pub async fn preflight_pending(
    runtime: &Runtime,
    owner: &str,
    document: &ManifestDocument,
    pending: &ManifestPending,
) -> anyhow::Result<()> {
    firemage_wire::ensure_asset_id(owner)?;
    crate::bootstrap::preflight(runtime, owner, document).await?;
    crate::preflight_credentials(runtime, owner, document).await?;
    crate::ensure_new_names(runtime, owner, document).await?;
    crate::mounts::preflight(runtime, owner, document).await?;
    crate::services::preflight(runtime, owner, document, &pending.secrets).await?;
    let secrets: BTreeSet<String> = runtime
        .secrets()
        .await?
        .list(owner)
        .await?
        .into_iter()
        .map(|secret| secret.name)
        .collect();
    for name in &document.secrets {
        anyhow::ensure!(
            secrets.contains(name)
                || document.secret_sources.contains_key(name)
                || pending.secrets.contains(name),
            missing("secret", name)
        );
    }
    let assets = firemage_queries::file_assets(&runtime.db, owner).await?;
    for asset in document.assets.iter().filter(|asset| asset.is_reference()) {
        anyhow::ensure!(
            assets.iter().any(|a| a.alias == asset.alias) || pending.assets.contains(&asset.alias),
            missing("asset", &asset.alias)
        );
    }
    let kernels = runtime.kernels().await?;
    for kernel in &document.kernels {
        let known = kernels.iter().any(|k| k.name == kernel.name);
        anyhow::ensure!(
            known || !kernel.is_reference() || pending.kernels.contains(&kernel.name),
            missing("kernel", &kernel.name)
        );
        if let Some(other) = kernels
            .iter()
            .find(|k| k.alias.as_deref() == Some(kernel.alias.as_str()) && k.name != kernel.name)
        {
            return Err(firemage_errors::conflict!(
                "kernel alias {:?} is held by kernel {}",
                kernel.alias,
                other.name
            ));
        }
    }
    let proxies: BTreeSet<String> = firemage_queries::upstream_proxies(&runtime.db, Some(owner))
        .await?
        .into_iter()
        .map(|proxy| proxy.alias)
        .chain(document.upstream_proxies.iter().map(|p| p.alias.clone()))
        .collect();
    for connection in document
        .kernels
        .iter()
        .filter_map(|row| row.connection.as_ref())
        .chain(
            document
                .assets
                .iter()
                .filter_map(|row| row.connection.as_ref()),
        )
        .chain(
            document
                .vms
                .iter()
                .flat_map(|row| row.config.vm.resource_connections()),
        )
    {
        if let firemage_wire::OutboundRoute::Proxy { proxy } = &connection.route {
            anyhow::ensure!(proxies.contains(proxy), missing("resource proxy", proxy));
        }
    }
    for policy in &document.egress {
        for alias in policy.policy.proxy_references() {
            anyhow::ensure!(proxies.contains(alias), missing("upstream proxy", alias));
        }
    }
    let providers = runtime.catalog_credential_providers(owner).await?;
    for reference in document
        .egress
        .iter()
        .flat_map(|entry| entry.policy.provider_references())
    {
        let source = document
            .credential_providers
            .iter()
            .find(|input| input.name == reference)
            .map(|input| &input.source)
            .or_else(|| {
                providers
                    .iter()
                    .find(|row| row.input.name == reference)
                    .map(|row| &row.input.source)
            })
            .ok_or_else(|| missing("signing credential provider", reference))?;
        firemage_errors::ensure_valid!(
            source.is_aws_provider(),
            "signing requires an AWS credential provider"
        );
    }
    // Network names are unique across accounts, so another owner's row would surface as a
    // create failure halfway through; refuse it here instead.
    for network in &document.networks {
        let holder = firemage_queries::network_owner(&runtime.db, &network.name).await?;
        firemage_errors::ensure_valid!(
            holder.is_none_or(|holder| holder == owner),
            "network {:?} belongs to another account",
            network.name
        );
    }
    for vm in &document.vms {
        let name = &vm.config.vm.name;
        let matches = firemage_queries::vms_by_name(&runtime.db, owner, name).await?;
        firemage_errors::ensure_state!(
            matches.len() <= 1,
            "ambiguous VM name {name:?}: {} VMs share it",
            matches.len()
        );
    }
    crate::service_bindings::ensure_valid(runtime, owner, document, &pending.secrets).await?;
    Ok(())
}
