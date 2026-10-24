use crate::VmSpec;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VmUpdateMode {
    Live,
    Restart,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VmUpdateCapability {
    pub field: String,
    pub mode: VmUpdateMode,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VmPendingUpdate {
    pub id: String,
    pub fields: Vec<String>,
    /// An absent error means the operation is still applying.
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VmUpdateStatus {
    pub spec_revision: String,
    #[serde(default)]
    pub legacy_shell: bool,
    pub fields: Vec<VmUpdateCapability>,
    pub operation: Option<VmPendingUpdate>,
}

/// Hash the typed spec with sorted JSON keys, independent of stored JSON formatting.
pub fn vm_spec_revision(spec: &VmSpec) -> anyhow::Result<String> {
    let mut normalized = spec.clone();
    normalized.normalize_kind();
    let value = serde_json::to_value(normalized)?;
    Ok(format!("{:x}", Sha256::digest(serde_json::to_vec(&value)?)))
}
