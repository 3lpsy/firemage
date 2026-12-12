use crate::{EgressPolicy, NetworkSpec, RunOverrides, UpstreamProxyInput, VmConfigDocument};
use serde::{Deserialize, Serialize};

/// A manifest with every file reference consumed: what `POST /v1/manifests/apply` takes.
/// Secrets are names only; kernels and assets without `url` must already exist.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ManifestDocument {
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub secret_sources: std::collections::BTreeMap<String, crate::VaultKvSource>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub identities: Vec<crate::ManifestIdentity>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub server_trust: Vec<crate::ManifestServerTrust>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub identity_bindings: Vec<crate::ManifestIdentityBindings>,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub service_maps: Vec<crate::ServiceMapDefinition>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mounts: Vec<crate::MountDefinition>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub credential_providers: Vec<crate::CredentialProviderInput>,
    pub version: u32,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub kernels: Vec<ManifestKernel>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub assets: Vec<ManifestAsset>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub secrets: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub networks: Vec<NetworkSpec>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub upstream_proxies: Vec<UpstreamProxyInput>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub egress: Vec<ManifestPolicy>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub vms: Vec<ManifestVm>,
}

/// A kernel by name: imported from `url` when absent, otherwise kept with its alias aligned.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestKernel {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<crate::OutboundConnection>,
    pub name: String,
    pub alias: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
}
impl ManifestKernel {
    /// True when the entry only names an existing kernel.
    pub fn is_reference(&self) -> bool {
        self.url.is_none()
    }
}

/// An asset by alias: imported from `url` when absent, otherwise left untouched.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestAsset {
    #[serde(default, skip_serializing_if = "is_default_asset_auth")]
    pub auth: crate::AssetSourceAuth,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git: Option<crate::GitSourceOptions>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<crate::OutboundConnection>,
    pub alias: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filename: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
}
fn is_default_asset_auth(auth: &crate::AssetSourceAuth) -> bool {
    *auth == crate::AssetSourceAuth::default()
}
impl ManifestAsset {
    pub fn is_reference(&self) -> bool {
        self.url.is_none()
    }

    pub fn validate(&self) -> anyhow::Result<()> {
        crate::ensure_asset_alias(&self.alias)?;
        self.auth.validate()?;
        if let Some(filename) = &self.filename {
            crate::FileAssetUpload {
                alias: self.alias.clone(),
                filename: filename.clone(),
            }
            .validate()?;
        }
        let Some(url) = &self.url else {
            firemage_errors::ensure_valid!(
                self.connection.is_none()
                    && self.git.is_none()
                    && is_default_asset_auth(&self.auth),
                "asset source options require a URL"
            );
            return super::ensure_import_source(
                &format!("asset {}", self.alias),
                None,
                self.sha256.as_deref(),
            );
        };
        let source = crate::RemoteResourceSource {
            auth: self.auth.clone(),
            git: self.git.clone(),
            resolved_commit: None,
            url: url.clone(),
            sha256: self.sha256.clone(),
            connection: self
                .connection
                .clone()
                .unwrap_or_else(crate::OutboundConnection::direct),
        };
        source.validate()?;
        firemage_errors::ensure_valid!(
            self.git.is_some() || self.filename.is_some(),
            "asset {}: file URL needs a filename",
            self.alias
        );
        Ok(())
    }
}

/// A portable egress policy whose rule and tunnel proxy references are aliases.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestPolicy {
    pub alias: String,
    pub policy: EgressPolicy,
}

/// A guest file copied to the host after the VM stops; missing files fail unless optional.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestOutput {
    pub path: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub optional: bool,
}

/// A portable VM document with its declared outputs and per-run overrides (Jobs only).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestVm {
    pub config: VmConfigDocument,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outputs: Vec<ManifestOutput>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overrides: Option<RunOverrides>,
}
