use crate::{AssetEntry, Entry, KernelEntry, Manifest, Output, PolicyEntry, SecretEntry};
use anyhow::Context;
use firemage_wire::{Asset, NetworkSpec, RunOverrides, UpstreamProxyInput, VmConfigDocument};
use serde::de::DeserializeOwned;
use std::path::{Path, PathBuf};

/// A parsed manifest and the directory every `file =` reference resolves against.
#[derive(Debug, Clone)]
pub struct Loaded {
    pub manifest: Manifest,
    pub base: PathBuf,
}

/// One VM with its document loaded and relative local disk paths absolutized.
#[derive(Debug, Clone)]
pub struct ResolvedVm {
    pub document: VmConfigDocument,
    pub outputs: Vec<Output>,
    pub overrides: Option<RunOverrides>,
}

/// A manifest with every file reference read; what `validate` and `apply` work on.
#[derive(Debug, Clone)]
pub struct Resolved {
    pub base: PathBuf,
    pub kernels: Vec<KernelEntry>,
    pub assets: Vec<AssetEntry>,
    pub networks: Vec<NetworkSpec>,
    pub upstream_proxies: Vec<UpstreamProxyInput>,
    pub egress: Vec<PolicyEntry>,
    pub secrets: Vec<SecretEntry>,
    pub vms: Vec<ResolvedVm>,
}

/// Replaces `${NAME}` with the environment variable `NAME`; `$$` is one literal dollar, so
/// `$${NAME}` stays as written. Every referenced variable must be set, so a missing value
/// fails before anything is created.
pub fn interpolate(text: &str) -> anyhow::Result<String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('$') {
        let (head, tail) = rest.split_at(start);
        out.push_str(head);
        if let Some(after) = tail.strip_prefix("$$") {
            out.push('$');
            rest = after;
        } else if tail.starts_with("${") {
            let end = tail.find('}').context("unterminated ${ in manifest")?;
            let name = &tail[2..end];
            crate::ensure_env_name(name)?;
            let value = std::env::var(name).with_context(|| {
                format!("manifest references unset environment variable {name}")
            })?;
            out.push_str(&value);
            rest = &tail[end + 1..];
        } else {
            out.push('$');
            rest = &tail[1..];
        }
    }
    out.push_str(rest);
    Ok(out)
}

pub fn parse(text: &str) -> anyhow::Result<Manifest> {
    anyhow::ensure!(text.len() <= 4 * 1024 * 1024, "manifest exceeds 4 MiB");
    let text = interpolate(text)?;
    let manifest: Manifest = toml::from_str(&text).context("invalid manifest TOML")?;
    anyhow::ensure!(
        manifest.version == 1,
        "unsupported manifest version {}; expected version = 1",
        manifest.version
    );
    Ok(manifest)
}

pub fn load(path: &Path) -> anyhow::Result<Loaded> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("reading manifest {}", path.display()))?;
    let base = std::fs::canonicalize(path)?
        .parent()
        .context("manifest has no parent directory")?
        .to_path_buf();
    Ok(Loaded {
        manifest: parse(&text)?,
        base,
    })
}

fn read_toml<T: DeserializeOwned>(base: &Path, file: &crate::RelPath) -> anyhow::Result<T> {
    let path = file.resolve(base)?;
    let text = std::fs::read_to_string(&path)?;
    anyhow::ensure!(text.len() <= 1024 * 1024, "{} exceeds 1 MiB", file.as_str());
    toml::from_str(&text).with_context(|| format!("invalid TOML in {}", file.as_str()))
}
fn entry<T: DeserializeOwned + Clone>(base: &Path, entry: &Entry<T>) -> anyhow::Result<T> {
    match entry {
        Entry::File { file } => read_toml(base, file),
        Entry::Inline(value) => Ok(value.clone()),
    }
}

impl Loaded {
    pub fn resolve(&self) -> anyhow::Result<Resolved> {
        let m = &self.manifest;
        let base = &self.base;
        let mut vms = Vec::with_capacity(m.vms.len());
        for vm in &m.vms {
            let mut document: VmConfigDocument = match (&vm.file, &vm.config) {
                (Some(file), None) => read_toml(base, file)?,
                (None, Some(config)) => config.clone(),
                _ => anyhow::bail!("each VM entry needs exactly one of file or config"),
            };
            absolutize_local(base, &mut document)?;
            let mut overrides = vm.overrides.clone();
            if let Some(file) = &vm.userdata_file {
                anyhow::ensure!(
                    overrides.as_ref().is_none_or(|o| o.userdata.is_none()),
                    "a VM entry names userdata_file or overrides.userdata, not both"
                );
                let text = std::fs::read_to_string(file.resolve(base)?)?;
                anyhow::ensure!(text.len() <= 1024 * 1024, "{} exceeds 1 MiB", file.as_str());
                overrides.get_or_insert_default().userdata = Some(interpolate(&text)?);
            }
            vms.push(ResolvedVm {
                document,
                outputs: vm.outputs.clone(),
                overrides,
            });
        }
        Ok(Resolved {
            base: base.clone(),
            kernels: m.kernels.clone(),
            assets: m.assets.clone(),
            networks: m
                .networks
                .iter()
                .map(|n| entry(base, n))
                .collect::<anyhow::Result<_>>()?,
            upstream_proxies: m
                .upstream_proxies
                .iter()
                .map(|p| entry(base, p))
                .collect::<anyhow::Result<_>>()?,
            egress: m
                .egress
                .iter()
                .map(|e| entry(base, e))
                .collect::<anyhow::Result<_>>()?,
            secrets: m.secrets.clone(),
            vms,
        })
    }
}

/// Relative `Asset::Local` paths are manifest-relative; absolute ones pass through so an
/// export round-trips. The runtime still enforces `local_asset_roots` on both.
fn absolutize_local(base: &Path, document: &mut VmConfigDocument) -> anyhow::Result<()> {
    let vm = &mut document.vm;
    for asset in vm
        .rootfs
        .iter_mut()
        .chain(vm.initrd.iter_mut())
        .chain(vm.drives.iter_mut().map(|drive| &mut drive.asset))
    {
        if let Asset::Local { path } = asset
            && path.is_relative()
        {
            let relative = crate::RelPath::new(path.to_string_lossy().into_owned())?;
            *path = base.join(relative.as_str());
        }
    }
    Ok(())
}
