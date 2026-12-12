use anyhow::Context;
use firemage_manifest::{
    AssetEntry, Entry, KernelEntry, Manifest, PolicyEntry, PolicySource, RelPath, SecretEntry,
    VmEntry,
};
use std::collections::HashSet;
use std::path::Path;

/// File names export controls, one set per output subdirectory, so an alias such as
/// `configs/app.env` or `../notes` never decides where bytes land.
#[derive(Default)]
struct FileNames(HashSet<String>);
impl FileNames {
    /// Maps every byte outside `[A-Za-z0-9._-]` to `_`, strips leading dots (no hidden or `..`
    /// names), falls back to `id` when nothing is left and suffixes `-<id[..8]>` on a clash.
    fn claim(&mut self, name: &str, id: &str) -> anyhow::Result<String> {
        let safe: String = name
            .bytes()
            .map(|b| {
                if b.is_ascii_alphanumeric() || b"._-".contains(&b) {
                    char::from(b)
                } else {
                    '_'
                }
            })
            .collect();
        let safe = safe.trim_start_matches('.');
        let mut file = if safe.is_empty() { id } else { safe }.to_string();
        if self.0.contains(&file) {
            file = format!("{file}-{}", id.get(..8).unwrap_or(id));
        }
        anyhow::ensure!(self.0.insert(file.clone()), "export file {file:?} is taken");
        Ok(file)
    }
}

/// Writes `OUT/manifest.toml` plus `kernels/`, `assets/` and `vms/` so `direct apply` on a
/// fresh directory recreates every resource. Secret values are never exported.
pub async fn export(data_dir: &Path, output: &Path) -> anyhow::Result<()> {
    let backend = firemage_cli_support::direct::open_readonly(firemage_config::Server {
        data_dir: Some(data_dir.to_path_buf()),
        ..Default::default()
    })
    .await?;
    let direct = backend.require_direct()?;
    let runtime = direct.runtime();
    let owner = direct.owner.as_str();
    let vms = firemage_queries::vms(&runtime.db, Some(owner)).await?;
    let mut vm_names = HashSet::new();
    for row in &vms {
        anyhow::ensure!(
            vm_names.insert(&row.name),
            "VM name {:?} is ambiguous; rename duplicate VMs before exporting",
            row.name
        );
    }
    std::fs::create_dir_all(output)?;
    for sub in ["kernels", "assets", "vms"] {
        std::fs::create_dir_all(output.join(sub))?;
    }
    let mut manifest = Manifest::new();
    super::export_credentials::catalog(runtime, owner, &mut manifest).await?;
    let catalog = firemage_kernels::Catalog::open(&runtime.config.kernel_dir())?;
    // Kernel names are already `[A-Za-z0-9._-]` and unique, so the name is its own fallback.
    let mut kernel_files = FileNames::default();
    for kernel in runtime.kernels().await? {
        let alias = kernel.alias.clone().with_context(|| {
            format!("assign an alias to kernel {} before exporting", kernel.name)
        })?;
        if let Some(source) = super::export_sources::source(
            runtime,
            owner,
            firemage_wire::ResourceSourceKind::Kernel,
            &kernel.name,
        )
        .await?
        {
            manifest.add_kernel(KernelEntry {
                connection: Some(source.connection),
                name: kernel.name.clone(),
                alias,
                file: None,
                url: Some(source.url),
                sha256: Some(super::export_sources::digest(catalog.file(&kernel.name)?)?),
            })?;
            continue;
        }
        let file = kernel_files.claim(&kernel.name, &kernel.name)?;
        manifest.add_kernel(KernelEntry {
            connection: None,
            name: kernel.name.clone(),
            alias,
            file: Some(RelPath::new(format!("kernels/{file}"))?),
            url: None,
            sha256: None,
        })?;
        catalog.copy(&kernel.name, &output.join("kernels").join(&file))?;
    }
    // The manifest entry is validated and recorded before any bytes are written, so a
    // failure leaves no stray file behind.
    let mut asset_files = FileNames::default();
    for asset in runtime.assets().refresh_file_assets(owner).await? {
        if let Some(source) = super::export_sources::source(
            runtime,
            owner,
            firemage_wire::ResourceSourceKind::FileAsset,
            &asset.id,
        )
        .await?
        {
            manifest.add_asset(AssetEntry {
                auth: source.auth,
                git: source.git,
                connection: Some(source.connection),
                alias: asset.alias.clone(),
                filename: asset.filename,
                file: None,
                url: Some(source.url),
                sha256: source.sha256,
            })?;
            continue;
        }
        let file = asset_files.claim(&asset.alias, &asset.id)?;
        manifest.add_asset(AssetEntry {
            auth: Default::default(),
            git: None,
            connection: None,
            alias: asset.alias.clone(),
            filename: asset.filename,
            file: Some(RelPath::new(format!("assets/{file}"))?),
            url: None,
            sha256: None,
        })?;
        let bytes = runtime
            .assets()
            .file_asset_content(owner, &asset.id)
            .await?;
        std::fs::write(output.join("assets").join(&file), bytes)?;
    }
    for network in runtime.networks(Some(owner)).await? {
        manifest.add_network(Entry::Inline(network.spec))?;
    }
    let proxies = runtime.catalog_proxies(Some(owner)).await?;
    for proxy in &proxies {
        manifest.add_upstream_proxy(Entry::Inline(proxy.input.clone()))?;
    }
    for policy in runtime.catalog_policies(Some(owner)).await? {
        let mut definition = policy.input.policy;
        super::export_credentials::policy(runtime, owner, &mut definition).await?;
        definition.map_proxy_references(|id| {
            proxies
                .iter()
                .find(|proxy| proxy.id == id)
                .map(|proxy| proxy.input.alias.clone())
                .context("policy references an unknown upstream proxy")
        })?;
        manifest.add_egress(Entry::Inline(PolicySource::try_from(PolicyEntry {
            alias: policy.input.alias,
            policy: definition,
        })?))?;
    }
    for map in runtime.service_maps(owner).await? {
        manifest.add_service_map(Entry::Inline(map.definition))?;
    }
    let providers = runtime.catalog_credential_providers(owner).await?;
    for provider in &providers {
        let mut input = provider.input.clone();
        if let firemage_wire::ProviderSource::VaultKv(vault) = &mut input.source
            && let firemage_wire::OutboundRoute::Proxy { proxy } = &mut vault.connection.route
        {
            *proxy = proxies
                .iter()
                .find(|row| row.id == *proxy)
                .context("Vault proxy is missing")?
                .input
                .alias
                .clone();
        }
        manifest.add_credential_provider(Entry::Inline(input))?;
    }
    for mount in runtime
        .catalog_mounts(owner)
        .await?
        .into_iter()
        .filter(|mount| mount.owner_id == owner)
    {
        let mut definition = mount.definition;
        if let firemage_wire::MountSource::S3 {
            credential_provider,
            upstream_proxy,
            connection,
            ..
        } = &mut definition.source
        {
            *credential_provider = providers
                .iter()
                .find(|row| row.id == *credential_provider)
                .context("mount provider is missing")?
                .input
                .name
                .clone();
            let selected_proxy = connection
                .as_mut()
                .and_then(|connection| match &mut connection.route {
                    firemage_wire::OutboundRoute::Proxy { proxy } => Some(proxy),
                    _ => None,
                })
                .or(upstream_proxy.as_mut());
            if let Some(reference) = selected_proxy {
                *reference = proxies
                    .iter()
                    .find(|row| row.id == *reference)
                    .context("mount proxy is missing")?
                    .input
                    .alias
                    .clone();
            }
        }
        manifest.add_mount(Entry::Inline(definition))?;
    }
    let mut secret_variables = HashSet::new();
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
        let source = match secret.source {
            firemage_wire::SecretSource::Stored => None,
            firemage_wire::SecretSource::VaultKv(mut source) => {
                source.provider = providers
                    .iter()
                    .find(|row| row.id == source.provider)
                    .context("Secret source provider is missing")?
                    .input
                    .name
                    .clone();
                Some(source)
            }
        };
        let env = source.is_none().then(|| {
            let base = format!("FIREMAGE_SECRET_{env}");
            let mut candidate = base.clone();
            let mut suffix = 2;
            while !secret_variables.insert(candidate.clone()) {
                candidate = format!("{base}_{suffix}");
                suffix += 1;
            }
            candidate
        });
        manifest.add_secret(Entry::Inline(SecretEntry {
            env,
            source,
            name: secret.name,
            file: None,
        }))?;
    }
    for row in vms {
        super::export_credentials::bindings(runtime, owner, &row.id, &row.name, &mut manifest)
            .await?;
        let toml = runtime.export_vm_config(owner, &row.id, true).await?;
        let toml =
            super::export_credentials::vm_config(runtime, owner, &row.id, &toml, &mut manifest)
                .await?;
        let file = format!("vms/{}.toml", row.name);
        std::fs::write(output.join(&file), firemage_manifest::escape(&toml))?;
        manifest.add_vm(VmEntry {
            userdata_file: None,
            file: Some(RelPath::new(file)?),
            base: None,
            config: None,
            append: None,
            outputs: Vec::new(),
            overrides: None,
        })?;
    }
    // Both files are read back with `${VAR}` interpolation, so every `$` is escaped.
    std::fs::write(
        output.join("manifest.toml"),
        firemage_manifest::escape(&manifest.to_toml()?),
    )?;
    eprintln!("exported {}", output.join("manifest.toml").display());
    // Applying the export to a new data directory creates every name again.
    let resolved = firemage_manifest::load(&output.join("manifest.toml"))?.resolve()?;
    let names = resolved.document().new_legacy_names(&Default::default());
    if !names.is_empty() {
        eprintln!(
            "warning: {} names predate the 0.23 alias rule ({}); rename them before applying this export to a new data directory",
            names.len(),
            names.join(", ")
        );
    }
    Ok(())
}
