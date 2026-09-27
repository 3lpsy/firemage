use crate::{EgressPolicy, NetworkSpec, RunOverrides, UpstreamProxyInput, VmConfigDocument};
use serde::{Deserialize, Serialize};

/// A manifest with every file reference consumed: what `POST /v1/manifests/apply` takes.
/// Secrets are names only; kernels and assets without `url` must already exist.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ManifestDocument {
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
    pub alias: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filename: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
}
impl ManifestAsset {
    pub fn is_reference(&self) -> bool {
        self.url.is_none()
    }
}

/// An egress policy naming its upstream proxy by alias instead of id.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestPolicy {
    pub alias: String,
    pub policy: EgressPolicy,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream_proxy: Option<String>,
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
