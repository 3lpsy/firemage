use crate::read::read_toml;
use crate::{AssetEntry, Entry, KernelEntry, Manifest, PolicyEntry, ResolvedVm, SecretEntry};
use firemage_errors::ExpectedContext;
use firemage_wire::{NetworkSpec, UpstreamProxyInput};
use serde::de::DeserializeOwned;
use std::path::{Path, PathBuf};

/// A parsed manifest and the directory every `file =` reference resolves against.
#[derive(Debug, Clone)]
pub struct Loaded {
    pub manifest: Manifest,
    pub base: PathBuf,
}

/// A manifest with every file reference read; what `validate` and `apply` work on.
#[derive(Debug, Clone)]
pub struct Resolved {
    pub identities: Vec<firemage_wire::ManifestIdentity>,
    pub server_trust: Vec<firemage_wire::ManifestServerTrust>,
    pub identity_bindings: Vec<firemage_wire::ManifestIdentityBindings>,
    pub service_maps: Vec<firemage_wire::ServiceMapDefinition>,
    pub mounts: Vec<firemage_wire::MountDefinition>,
    pub credential_providers: Vec<firemage_wire::CredentialProviderInput>,
    pub base: PathBuf,
    pub kernels: Vec<KernelEntry>,
    pub assets: Vec<AssetEntry>,
    pub networks: Vec<NetworkSpec>,
    pub upstream_proxies: Vec<UpstreamProxyInput>,
    pub egress: Vec<PolicyEntry>,
    pub secrets: Vec<SecretEntry>,
    pub vms: Vec<ResolvedVm>,
}

/// Manifest text up to this size; referenced documents are capped at 1 MiB.
const MANIFEST_MAX_BYTES: u64 = 4 * 1024 * 1024;

/// The manifest with `${VAR}` interpolated; what `load` and the apply paths read.
pub fn parse(text: &str) -> anyhow::Result<Manifest> {
    ensure_size(text)?;
    parse_manifest(&crate::interpolate_toml(text)?)
}

/// The manifest as written, for `manifest add|remove`, which rewrite the file: `${VAR}` and
/// `$$` inside strings survive byte for byte. A template outside a string cannot parse.
pub fn parse_raw(text: &str) -> anyhow::Result<Manifest> {
    ensure_size(text)?;
    parse_manifest(text).map_err(|error| {
        if text.contains("${") {
            firemage_errors::invalid!(
                "manifest add and remove rewrite the file and cannot keep this ${{VAR}}: {error:#}; edit it by hand"
            )
        } else {
            error
        }
    })
}

fn ensure_size(text: &str) -> anyhow::Result<()> {
    firemage_errors::ensure_valid!(
        text.len() as u64 <= MANIFEST_MAX_BYTES,
        "manifest exceeds 4 MiB"
    );
    Ok(())
}

fn parse_manifest(text: &str) -> anyhow::Result<Manifest> {
    let mut manifest: Manifest =
        firemage_redact::from_toml(text).context_invalid("invalid manifest TOML")?;
    firemage_errors::ensure_valid!(
        manifest.version == 1,
        "unsupported manifest version {}; expected version = 1",
        manifest.version
    );
    crate::vm::type_configs(text, &mut manifest)?;
    Ok(manifest)
}

pub fn load(path: &Path) -> anyhow::Result<Loaded> {
    let text = crate::read::read_text(path, MANIFEST_MAX_BYTES)
        .context_invalid(format!("reading manifest {}", path.display()))?;
    let base = std::fs::canonicalize(path)?
        .parent()
        .context_invalid("manifest has no parent directory")?
        .to_path_buf();
    Ok(Loaded {
        manifest: parse(&text)?,
        base,
    })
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
        Ok(Resolved {
            identities: m.identities.clone(),
            server_trust: m.server_trust.clone(),
            identity_bindings: m.identity_bindings.clone(),
            service_maps: m
                .service_maps
                .iter()
                .map(|value| entry(base, value))
                .collect::<anyhow::Result<_>>()?,
            mounts: m
                .mounts
                .iter()
                .map(|value| entry(base, value))
                .collect::<anyhow::Result<_>>()?,
            credential_providers: m
                .credential_providers
                .iter()
                .map(|value| entry(base, value))
                .collect::<anyhow::Result<_>>()?,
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
                .map(|e| crate::egress::resolve(base, e))
                .collect::<anyhow::Result<_>>()?,
            secrets: crate::secrets::resolve(base, &m.secrets)?,
            vms: m
                .vms
                .iter()
                .enumerate()
                .map(|(index, vm)| crate::vm::resolve(base, index + 1, vm))
                .collect::<anyhow::Result<_>>()?,
        })
    }
}
