use super::ManifestDocument;
use serde::{Deserialize, Serialize};

/// `POST /v1/manifests/apply`: the document plus the VMs to start afterwards, in order.
/// `None` starts every VM in document order; `[]` only converges the catalog. `rebuild`
/// rebuilds the root disk of each existing VM whose document names a different root image.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestApply {
    pub document: ManifestDocument,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rebuild: bool,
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
            firemage_errors::ensure_valid!(
                self.document
                    .vms
                    .iter()
                    .any(|vm| &vm.config.vm.name == name),
                "start names unknown VM {name:?}"
            );
            firemage_errors::ensure_valid!(seen.insert(name), "start names VM {name:?} twice");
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
    /// A VM kept its stored definition because its state cannot take the change.
    Pending,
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
    /// VM fields this apply changed or, when pending, the fields still waiting.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<String>,
    /// The VM was running, paused or ready when its change applied.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub live: bool,
    /// Why a pending VM kept its stored definition.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}
impl AppliedResource {
    pub fn new(key: &str, id: Option<String>, action: AppliedAction) -> Self {
        Self {
            key: key.into(),
            id,
            action,
            run: None,
            fields: Vec::new(),
            live: false,
            reason: None,
        }
    }
    /// Refuses a pending VM: starting it would boot the definition the manifest replaces.
    pub fn ensure_runnable(&self) -> anyhow::Result<()> {
        if self.action != AppliedAction::Pending {
            return Ok(());
        }
        // A Stop or an unfinished live update defers before any field is compared.
        firemage_errors::ensure_valid!(
            !self.fields.is_empty(),
            "VM {} cannot take changes now ({}); apply again once it settles",
            self.key,
            self.reason.as_deref().unwrap_or("its state is changing")
        );
        Err(firemage_errors::invalid!(
            "VM {} has changes waiting for a restart ({}); stop it and apply again",
            self.key,
            self.fields.join(", ")
        ))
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub secret_sources: Vec<AppliedResource>,
    pub server_trust: Vec<AppliedResource>,
    pub identity_bindings: Vec<AppliedResource>,
    pub service_maps: Vec<AppliedResource>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mounts: Vec<AppliedResource>,
    pub credential_providers: Vec<AppliedResource>,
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
