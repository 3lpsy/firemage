use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Most files a bundle may carry.
pub const BUNDLE_MAX_FILES: usize = 1024;
/// Most decoded file bytes a bundle may carry in all.
pub const BUNDLE_MAX_BYTES: usize = 8 * 1024 * 1024;

/// `POST /v1/manifests/bundle/{plan,apply}`: a manifest directory rendered by the server.
/// `files` maps relative paths to base64 bytes, `${VAR}` reads only `variables`, and no secret
/// value travels: an `env` or `file` secret must already exist.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestBundle {
    pub manifest: String,
    pub files: BTreeMap<String, String>,
    #[serde(default)]
    pub variables: BTreeMap<String, String>,
    /// Apply only: rebuild VMs whose document names a different root image.
    #[serde(default)]
    pub rebuild: bool,
}

/// What applying a bundle would change; empty `differences` means it has converged.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestBundlePlan {
    pub differences: Vec<PlannedChange>,
    /// Changes the VM's state would defer until it stops; not counted as differences.
    pub pending: Vec<PlannedPending>,
    /// Every secret name the document requires.
    pub secrets: Vec<String>,
    /// A later section could not be compared before an earlier difference is applied.
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlannedChange {
    pub section: String,
    pub key: String,
    pub action: super::AppliedAction,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlannedPending {
    pub section: String,
    pub key: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl ManifestBundle {
    /// Bounds only; paths, names and contents are checked when the bundle is rendered.
    pub fn validate(&self) -> anyhow::Result<()> {
        firemage_errors::ensure_valid!(
            !self.files.is_empty() && self.files.len() <= BUNDLE_MAX_FILES,
            "a bundle carries 1-{BUNDLE_MAX_FILES} files"
        );
        firemage_errors::ensure_valid!(
            self.files.contains_key(&self.manifest),
            "the bundle's manifest must be one of its files"
        );
        firemage_errors::ensure_valid!(
            self.variables.len() <= 1024,
            "a bundle carries at most 1024 variables"
        );
        for (name, value) in &self.variables {
            firemage_errors::ensure_valid!(
                value.len() <= 65536 && !value.contains('\0'),
                "variable {name}: at most 65536 bytes without NUL"
            );
        }
        Ok(())
    }
}
