use crate::{Asset, RunOverrides, VmSpec};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VmState {
    Defined,
    Ready,
    Starting,
    Running,
    Paused,
    Stopping,
    Stopped,
    Failed,
    Unknown,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Vm {
    pub id: String,
    pub owner_id: String,
    pub spec: VmSpec,
    #[serde(default)]
    pub spec_revision: String,
    pub state: VmState,
    pub error: Option<String>,
    /// Exact run created by a successful Job Start action.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_operation: Option<super::VmStopOperation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shutdown_operation: Option<super::VmShutdownOperation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maintenance_operation: Option<super::VmMaintenanceOperation>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "kebab-case", deny_unknown_fields)]
pub enum VmAction {
    /// Boots the VM; a Job may carry per-run overrides, a Persistent VM rejects them.
    Start {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        overrides: Option<RunOverrides>,
    },
    Prepare,
    Launch,
    Pause,
    Resume,
    Shutdown,
    /// Gracefully shuts down a managed Persistent VM, then cold starts it.
    Restart,
    Stop,
    /// Stops only if this run is still active; a later run is left alone.
    StopRun {
        run_id: String,
    },
    Refresh,
    Snapshot {
        snapshot_path: String,
        memory_path: String,
    },
    Restore {
        snapshot_path: String,
        memory_path: String,
    },
    Metadata {
        value: Value,
    },
    /// Replaces a stopped root or Job base disk; Persistent data volumes and Job runs stay.
    Rebuild {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rootfs: Option<Asset>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        start: bool,
    },
}
/// `Metadata` carries MMDS values; every other variant prints as derived.
impl std::fmt::Debug for VmAction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Start { overrides } => f
                .debug_struct("Start")
                .field("overrides", overrides)
                .finish(),
            Self::Snapshot {
                snapshot_path,
                memory_path,
            } => f
                .debug_struct("Snapshot")
                .field("snapshot_path", snapshot_path)
                .field("memory_path", memory_path)
                .finish(),
            Self::Restore {
                snapshot_path,
                memory_path,
            } => f
                .debug_struct("Restore")
                .field("snapshot_path", snapshot_path)
                .field("memory_path", memory_path)
                .finish(),
            Self::Metadata { .. } => f
                .debug_struct("Metadata")
                .field("value", &firemage_redact::Redacted)
                .finish(),
            Self::Rebuild { rootfs, start } => f
                .debug_struct("Rebuild")
                .field("rootfs", rootfs)
                .field("start", start)
                .finish(),
            Self::Prepare => f.write_str("Prepare"),
            Self::Launch => f.write_str("Launch"),
            Self::Pause => f.write_str("Pause"),
            Self::Resume => f.write_str("Resume"),
            Self::Shutdown => f.write_str("Shutdown"),
            Self::Restart => f.write_str("Restart"),
            Self::Stop => f.write_str("Stop"),
            Self::StopRun { run_id } => f.debug_struct("StopRun").field("run_id", run_id).finish(),
            Self::Refresh => f.write_str("Refresh"),
        }
    }
}

impl VmAction {
    pub fn start() -> Self {
        Self::Start { overrides: None }
    }
    /// Kebab-case action name used for activity records (`vm.<label>`).
    pub fn label(&self) -> &'static str {
        match self {
            Self::Start { .. } => "start",
            Self::Prepare => "prepare",
            Self::Launch => "launch",
            Self::Pause => "pause",
            Self::Resume => "resume",
            Self::Shutdown => "shutdown",
            Self::Restart => "restart",
            Self::Stop => "stop",
            Self::StopRun { .. } => "stop-run",
            Self::Refresh => "refresh",
            Self::Snapshot { .. } => "snapshot",
            Self::Restore { .. } => "restore",
            Self::Metadata { .. } => "metadata",
            Self::Rebuild { .. } => "rebuild",
        }
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawRequest {
    pub method: String,
    pub path: String,
    pub body: Option<Value>,
}
#[derive(Serialize, Deserialize)]
pub struct RawResponse {
    pub status: u16,
    pub body: Value,
}
