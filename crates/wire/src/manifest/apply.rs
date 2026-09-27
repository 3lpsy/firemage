use super::ManifestDocument;
use serde::{Deserialize, Serialize};

/// `POST /v1/manifests/apply`: the document plus the VMs to start afterwards, in order.
/// `None` starts every VM in document order; `[]` only converges the catalog.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestApply {
    pub document: ManifestDocument,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<Vec<String>>,
}
impl ManifestApply {
    /// The VM names to start, in order.
    pub fn start_names(&self) -> Vec<String> {
        match &self.start {
            Some(names) => names.clone(),
            None => self
                .document
                .vms
                .iter()
                .map(|vm| vm.config.vm.name.clone())
                .collect(),
        }
    }
    /// Every start name must be a distinct VM of the document; the document is validated
    /// separately.
    pub fn validate(&self) -> anyhow::Result<()> {
        let mut seen = std::collections::BTreeSet::new();
        for name in self.start.iter().flatten() {
            anyhow::ensure!(
                self.document
                    .vms
                    .iter()
                    .any(|vm| &vm.config.vm.name == name),
                "start names unknown VM {name:?}"
            );
            anyhow::ensure!(seen.insert(name), "start names VM {name:?} twice");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AppliedAction {
    Created,
    Updated,
    Unchanged,
}

/// One resource after apply: its manifest key (name or alias), catalog id and, for a
/// started Job, the run it began.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppliedResource {
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub action: AppliedAction,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<AppliedRun>,
}
impl AppliedResource {
    pub fn new(key: &str, id: Option<String>, action: AppliedAction) -> Self {
        Self {
            key: key.into(),
            id,
            action,
            run: None,
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppliedRun {
    pub id: String,
    pub number: u32,
}

/// Per-section results in apply order; a failure response carries the part that landed.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ManifestApplied {
    pub kernels: Vec<AppliedResource>,
    pub assets: Vec<AppliedResource>,
    pub networks: Vec<AppliedResource>,
    pub upstream_proxies: Vec<AppliedResource>,
    pub egress: Vec<AppliedResource>,
    pub vms: Vec<AppliedResource>,
}

/// The section and key an apply stopped at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailedResource {
    pub section: String,
    pub key: String,
}

/// Error body of `POST /v1/manifests/apply`: the message, what was applied before the
/// failure and, when one resource caused it, which.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManifestApplyFailure {
    pub error: String,
    #[serde(default)]
    pub applied: ManifestApplied,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed: Option<FailedResource>,
}
