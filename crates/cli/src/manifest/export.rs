use anyhow::Context;
use firemage_manifest::{
    AssetEntry, Entry, KernelEntry, Manifest, PolicyEntry, RelPath, SecretEntry, VmEntry,
};
use std::path::Path;

/// Writes `OUT/manifest.toml` plus `kernels/`, `assets/` and `vms/` so `direct apply` on a
/// fresh directory recreates every resource. Secret values are never exported.
pub async fn export(data_dir: &Path, output: &Path) -> anyhow::Result<()> {
    let backend = crate::direct::open_readonly(firemage_config::Server {
        data_dir: Some(data_dir.to_path_buf()),
        ..Default::default()
    })
    .await?;
    let direct = backend.direct().expect("direct backend");
    let runtime = direct.runtime();
    let owner = direct.owner.as_str();
    std::fs::create_dir_all(output)?;
    for sub in ["kernels", "assets", "vms"] {
        std::fs::create_dir_all(output.join(sub))?;
    }
    let mut manifest = Manifest::new();
    let catalog = firemage_kernels::Catalog::open(&runtime.config.kernel_dir())?;
    for kernel in runtime.kernels().await? {
        let alias = kernel.alias.clone().with_context(|| {
            format!("assign an alias to kernel {} before exporting", kernel.name)
        })?;
        catalog.copy(&kernel.name, &output.join("kernels").join(&kernel.name))?;
        manifest.add_kernel(KernelEntry {
            name: kernel.name.clone(),
            alias,
            file: Some(RelPath::new(format!("kernels/{}", kernel.name))?),
            url: None,
            sha256: None,
        })?;
    }
    for asset in runtime.refresh_file_assets(owner).await? {
        let bytes = runtime.file_asset_content(owner, &asset.id).await?;
        std::fs::write(output.join("assets").join(&asset.alias), bytes)?;
        manifest.add_asset(AssetEntry {
            alias: asset.alias.clone(),
            filename: asset.filename,
            file: Some(RelPath::new(format!("assets/{}", asset.alias))?),
            url: None,
            sha256: None,
        })?;
    }
    for network in runtime.networks(Some(owner)).await? {
        manifest.add_network(Entry::Inline(network.spec))?;
    }
    let proxies = runtime.catalog_proxies(Some(owner)).await?;
    for proxy in &proxies {
        manifest.add_upstream_proxy(Entry::Inline(proxy.input.clone()))?;
    }
    for policy in runtime.catalog_policies(Some(owner)).await? {
        let upstream_proxy = match &policy.input.upstream_proxy_id {
            Some(id) => Some(
                proxies
                    .iter()
                    .find(|proxy| &proxy.id == id)
                    .map(|proxy| proxy.input.alias.clone())
                    .context("policy references an unknown upstream proxy")?,
            ),
            None => None,
        };
        manifest.add_egress(Entry::Inline(PolicyEntry {
            alias: policy.input.alias,
            policy: policy.input.policy,
            upstream_proxy,
        }))?;
    }
    for secret in runtime.secrets().await?.list(owner).await? {
        let env: String = secret
            .name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_uppercase()
                } else {
                    '_'
                }
            })
            .collect();
        manifest.add_secret(SecretEntry {
            name: secret.name,
            env: format!("FIREMAGE_SECRET_{env}"),
        })?;
    }
    for row in firemage_queries::vms(&runtime.db, Some(owner)).await? {
        let toml = runtime.export_vm_config(owner, &row.id, true).await?;
        let file = format!("vms/{}.toml", row.name);
        std::fs::write(output.join(&file), toml)?;
        manifest.add_vm(VmEntry {
            userdata_file: None,
            file: Some(RelPath::new(file)?),
            config: None,
            outputs: Vec::new(),
            overrides: None,
        })?;
    }
    std::fs::write(output.join("manifest.toml"), manifest.to_toml()?)?;
    eprintln!("exported {}", output.join("manifest.toml").display());
    Ok(())
}
