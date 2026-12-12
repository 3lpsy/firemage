use super::ManifestDocument;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// `POST /v1/manifests/preflight`: the document and what the client writes before applying
/// it. The server runs apply's reference checks with `pending` counted as present.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestPreflight {
    pub document: ManifestDocument,
    #[serde(default)]
    pub pending: ManifestPending,
}

/// Secret names, asset aliases and kernel names the client uploads after a clean preflight.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ManifestPending {
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub secrets: BTreeSet<String>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub assets: BTreeSet<String>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub kernels: BTreeSet<String>,
}

impl ManifestPreflight {
    /// Each pending name must be one the document references without importing it, so a
    /// client cannot waive any other check.
    pub fn validate(&self) -> anyhow::Result<()> {
        let document = &self.document;
        for name in &self.pending.secrets {
            firemage_errors::ensure_valid!(
                document.secrets.contains(name) && !document.secret_sources.contains_key(name),
                "pending secret {name:?} is not a secret of the document"
            );
        }
        for alias in &self.pending.assets {
            firemage_errors::ensure_valid!(
                document
                    .assets
                    .iter()
                    .any(|asset| asset.alias == *alias && asset.is_reference()),
                "pending asset {alias:?} is not an asset reference of the document"
            );
        }
        for name in &self.pending.kernels {
            firemage_errors::ensure_valid!(
                document
                    .kernels
                    .iter()
                    .any(|kernel| kernel.name == *name && kernel.is_reference()),
                "pending kernel {name:?} is not a kernel reference of the document"
            );
        }
        Ok(())
    }
}
