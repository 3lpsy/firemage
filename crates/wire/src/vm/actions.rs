use crate::{RunOverrides, VmSpec};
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
    Stopped,
    Failed,
    Unknown,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Vm {
    pub id: String,
    pub owner_id: String,
    pub spec: VmSpec,
    pub state: VmState,
    pub error: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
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
    Stop,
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
            Self::Stop => "stop",
            Self::Refresh => "refresh",
            Self::Snapshot { .. } => "snapshot",
            Self::Restore { .. } => "restore",
            Self::Metadata { .. } => "metadata",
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
