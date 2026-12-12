use crate::{Entry, RelPath};
use firemage_wire::{NetworkSpec, UpstreamProxyInput};
use serde::{Deserialize, Serialize};

/// Everything a `direct` data directory is built from. Section names mirror the CLI
/// resources; secrets name where their value comes from, never the value.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Manifest {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub identities: Vec<firemage_wire::ManifestIdentity>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub server_trust: Vec<firemage_wire::ManifestServerTrust>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub identity_bindings: Vec<firemage_wire::ManifestIdentityBindings>,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub service_maps: Vec<Entry<firemage_wire::ServiceMapDefinition>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mounts: Vec<Entry<firemage_wire::MountDefinition>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub credential_providers: Vec<Entry<firemage_wire::CredentialProviderInput>>,
    pub version: u32,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub kernels: Vec<KernelEntry>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub assets: Vec<AssetEntry>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub networks: Vec<Entry<NetworkSpec>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub upstream_proxies: Vec<Entry<UpstreamProxyInput>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub egress: Vec<Entry<crate::PolicySource>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub secrets: Vec<Entry<crate::SecretEntry>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub vms: Vec<crate::VmEntry>,
}
impl Manifest {
    pub fn new() -> Self {
        Self {
            version: 1,
            ..Default::default()
        }
    }
}

/// A kernel uploaded from `file` or imported from `url`; exactly one of the two.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KernelEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<firemage_wire::OutboundConnection>,
    pub name: String,
    pub alias: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<RelPath>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssetEntry {
    #[serde(default, skip_serializing_if = "is_default_asset_auth")]
    pub auth: firemage_wire::AssetSourceAuth,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git: Option<firemage_wire::GitSourceOptions>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<firemage_wire::OutboundConnection>,
    pub alias: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub filename: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<RelPath>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
}

fn is_default_asset_auth(auth: &firemage_wire::AssetSourceAuth) -> bool {
    *auth == firemage_wire::AssetSourceAuth::default()
}

/// Environment variable names: `[A-Za-z_][A-Za-z0-9_]{0,127}`.
pub fn ensure_env_name(name: &str) -> anyhow::Result<()> {
    let mut chars = name.chars();
    firemage_errors::ensure_valid!(
        name.len() <= 128
            && chars
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && chars.all(|c| c.is_ascii_alphanumeric() || c == '_'),
        "environment variable name {name:?} is invalid"
    );
    Ok(())
}
