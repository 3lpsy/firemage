use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VmStopPhase {
    Queued,
    SyncingMounts,
    StoppingProcess,
    CleaningUp,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VmStopOperation {
    pub id: String,
    pub started_at_ms: u64,
    pub phase: VmStopPhase,
}
