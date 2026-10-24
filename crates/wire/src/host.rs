use serde::{Deserialize, Serialize};

/// Host overview shared by `GET /v1/host` and the CLI `host` command.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostSummary {
    pub version: String,
    /// Only a daemon has an uptime; `direct` omits it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uptime_seconds: Option<u64>,
    pub kvm_available: bool,
    pub cpus: usize,
    pub memory_total_bytes: u64,
    pub memory_available_bytes: u64,
    pub vms: VmCounts,
    pub networks: usize,
    /// Administrators see the user count; other callers get `null`.
    pub users: Option<usize>,
    /// Preflight findings, only reported by `direct`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<HostFinding>,
    /// Allocated directory usage; visible only to administrators.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage: Option<HostStorage>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostStorage {
    pub measured_at: u64,
    pub directories: Vec<DirectoryUsage>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DirectoryUsage {
    pub name: String,
    pub path: String,
    pub allocated_bytes: u64,
    /// False means the total is partial, for example due to permissions or scan limits.
    pub complete: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VmCounts {
    pub total: usize,
    pub running: usize,
    pub paused: usize,
    pub stopped: usize,
    pub failed: usize,
    pub defined: usize,
    pub ready: usize,
    pub unknown: usize,
    pub starting: usize,
}
impl VmCounts {
    pub fn add(&mut self, state: &str) {
        self.total += 1;
        match state {
            "running" => self.running += 1,
            "paused" => self.paused += 1,
            "stopped" => self.stopped += 1,
            "failed" => self.failed += 1,
            "defined" => self.defined += 1,
            "ready" => self.ready += 1,
            "unknown" => self.unknown += 1,
            "starting" => self.starting += 1,
            _ => {}
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FindingSeverity {
    Warn,
    Fail,
}

/// One privilege or tooling check result from the engine preflight.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostFinding {
    pub check: String,
    pub severity: FindingSeverity,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActivityEntry {
    pub id: String,
    pub at: i64,
    pub actor: String,
    pub action: String,
    pub resource: String,
}
