use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VmShutdownPhase {
    Unconfirmed,
    Accepted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VmShutdownOperation {
    pub id: String,
    pub requested_at_ms: Option<u64>,
    pub phase: VmShutdownPhase,
}
