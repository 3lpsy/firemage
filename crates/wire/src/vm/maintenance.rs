use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VmMaintenanceKind {
    Rebuild,
    RefreshBase,
    Restart,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VmMaintenancePhase {
    Preparing,
    Replacing,
    ShuttingDown,
    Starting,
    Complete,
    Failed,
    Interrupted,
}

impl VmMaintenancePhase {
    pub fn is_active(self) -> bool {
        matches!(
            self,
            Self::Preparing | Self::Replacing | Self::ShuttingDown | Self::Starting
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VmMaintenanceOperation {
    pub id: String,
    pub kind: VmMaintenanceKind,
    pub phase: VmMaintenancePhase,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}
