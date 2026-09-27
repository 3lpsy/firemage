use anyhow::Context;
use firemage_runtime::Runtime;
use firemage_wire::ManifestDocument;
use std::collections::BTreeSet;

fn missing(kind: &'static str, key: &str) -> anyhow::Error {
    anyhow::Error::new(firemage_queries::NotFound(kind))
        .context(format!("{kind} {key:?} not found"))
}

/// Read-only checks against `owner`'s library before anything is applied: every reference
/// resolves, kernel aliases are free, network names are not held by another account, and
/// VM names are unique and idle. Reference misses are `NotFound` errors.
pub async fn preflight(
    runtime: &Runtime,
    owner: &str,
    document: &ManifestDocument,
) -> anyhow::Result<()> {
    firemage_wire::ensure_asset_id(owner)?;
    let secrets: BTreeSet<String> = runtime
        .secrets()
        .await?
        .list(owner)
        .await?
        .into_iter()
        .map(|secret| secret.name)
        .collect();
    for name in &document.secrets {
        anyhow::ensure!(secrets.contains(name), missing("secret", name));
    }
    let assets = firemage_queries::file_assets(&runtime.db, owner).await?;
    for asset in document.assets.iter().filter(|asset| asset.is_reference()) {
        anyhow::ensure!(
            assets.iter().any(|a| a.alias == asset.alias),
            missing("asset", &asset.alias)
        );
    }
    let kernels = runtime.kernels().await?;
    for kernel in &document.kernels {
        let known = kernels.iter().any(|k| k.name == kernel.name);
        anyhow::ensure!(
            known || !kernel.is_reference(),
            missing("kernel", &kernel.name)
        );
        if let Some(other) = kernels
            .iter()
            .find(|k| k.alias.as_deref() == Some(kernel.alias.as_str()) && k.name != kernel.name)
        {
            anyhow::bail!(
                "kernel alias {:?} is held by kernel {}",
                kernel.alias,
                other.name
            );
        }
    }
    let proxies: BTreeSet<String> = firemage_queries::upstream_proxies(&runtime.db, Some(owner))
        .await?
        .into_iter()
        .map(|proxy| proxy.alias)
        .chain(document.upstream_proxies.iter().map(|p| p.alias.clone()))
        .collect();
    for policy in &document.egress {
        if let Some(alias) = &policy.upstream_proxy {
            anyhow::ensure!(proxies.contains(alias), missing("upstream proxy", alias));
        }
    }
    // Network names are unique across accounts, so another owner's row would surface as a
    // create failure halfway through; refuse it here instead.
    for network in &document.networks {
        let holder = firemage_queries::network_owner(&runtime.db, &network.name).await?;
        anyhow::ensure!(
            holder.is_none_or(|holder| holder == owner),
            "network {:?} belongs to another account",
            network.name
        );
    }
    for vm in &document.vms {
        let name = &vm.config.vm.name;
        let mut matches = firemage_queries::vms_by_name(&runtime.db, owner, name).await?;
        anyhow::ensure!(
            matches.len() <= 1,
            "ambiguous VM name {name:?}: {} VMs share it",
            matches.len()
        );
        if let Some(row) = matches.pop() {
            // Under the VM lock: an unlocked refresh could finalize a start in progress.
            let _guard = runtime.lock(&row.id).await;
            let current = runtime
                .refresh(row)
                .await
                .with_context(|| format!("VM {name}"))?;
            anyhow::ensure!(
                matches!(current.state.as_str(), "defined" | "stopped" | "failed"),
                "VM {name} is {}; stop it before applying",
                current.state
            );
        }
    }
    Ok(())
}
