use crate::{EnvironmentValue, VmSpec, Workload};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// Per-run changes applied over a Job's stored spec at start; every field is optional.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunOverrides {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<Vec<String>>,
    /// Merged over the VM environment: override keys win, other keys are inherited.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<BTreeMap<String, EnvironmentValue>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub userdata: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vcpus: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_mib: Option<u32>,
    /// Replaces the VM's monitoring setting for this run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monitoring: Option<crate::MonitoringSpec>,
}

/// Environment values, userdata, metadata and argv can hold credentials; keys and sizes print.
impl std::fmt::Debug for RunOverrides {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use firemage_redact::{Items, Len, Redacted};
        f.debug_struct("RunOverrides")
            .field("command", &self.command.as_ref().map(|c| Items(c.len())))
            .field(
                "environment",
                &self.environment.as_ref().map(BTreeMap::keys),
            )
            .field("userdata", &self.userdata.as_ref().map(|u| Len(u.len())))
            .field("metadata", &self.metadata.as_ref().map(|_| Redacted))
            .field("vcpus", &self.vcpus)
            .field("memory_mib", &self.memory_mib)
            .field("monitoring", &self.monitoring)
            .finish()
    }
}

impl RunOverrides {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
    /// Bounds the only input `VmSpec::validate` does not size itself.
    pub fn validate(&self) -> anyhow::Result<()> {
        if let Some(metadata) = &self.metadata {
            anyhow::ensure!(
                serde_json::to_vec(metadata)?.len() <= 64 * 1024,
                "run metadata exceeds 64 KiB"
            );
        }
        Ok(())
    }
    /// The effective spec for one run; the merged result passes the full spec validation.
    pub fn apply(&self, spec: &VmSpec) -> anyhow::Result<VmSpec> {
        self.validate()?;
        let mut effective = spec.clone();
        if let Some(command) = &self.command {
            effective
                .workload
                .get_or_insert_with(Workload::default)
                .command = Some(command.clone());
        }
        if let Some(environment) = &self.environment {
            effective
                .environment
                .extend(environment.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        if let Some(userdata) = &self.userdata {
            effective.userdata = Some(userdata.clone());
            effective.userdata_asset = None;
            effective.userdata_asset_refresh = Default::default();
        }
        if let Some(metadata) = &self.metadata {
            effective.metadata = Some(metadata.clone());
        }
        if let Some(vcpus) = self.vcpus {
            effective.vcpus = vcpus;
        }
        if let Some(memory_mib) = self.memory_mib {
            effective.memory_mib = memory_mib;
        }
        if let Some(monitoring) = &self.monitoring {
            effective.monitoring = monitoring.clone();
        }
        effective.validate()?;
        effective.ensure_resolved_mmds()?;
        Ok(effective)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RunState {
    Starting,
    Running,
    Paused,
    Stopping,
    Stopped,
    Failed,
    Unknown,
}
impl RunState {
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Stopped | Self::Failed)
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Starting => "starting",
            Self::Running => "running",
            Self::Paused => "paused",
            Self::Stopping => "stopping",
            Self::Stopped => "stopped",
            Self::Failed => "failed",
            Self::Unknown => "unknown",
        }
    }
    pub fn parse(value: &str) -> Self {
        serde_json::from_value(Value::String(value.into())).unwrap_or(Self::Unknown)
    }
}

/// One execution of a Job: its own disk clone, logs, status and guest exit code.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Run {
    pub id: String,
    pub vm_id: String,
    pub number: u32,
    pub state: RunState,
    pub exit_code: Option<i32>,
    pub error: Option<String>,
    pub started_at: i64,
    pub finished_at: Option<i64>,
    pub overrides: Option<RunOverrides>,
    /// Apparent size of the run disk and drive clones; an upper bound under reflink.
    pub disk_bytes: u64,
    /// Current host allocation; omitted when the disks cannot be measured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk_usage: Option<RunDiskUsage>,
    /// Network monitoring rows recorded for this run.
    #[serde(default)]
    pub network_rows: u64,
    /// Bytes of pcap on disk for this run.
    #[serde(default)]
    pub network_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunDiskUsage {
    pub capacity_bytes: u64,
    pub allocated_bytes: u64,
    /// Unshared allocation, including metadata counted by the filesystem.
    pub used_bytes: Option<u64>,
    /// Unknown when the filesystem cannot reliably identify shared extents.
    pub shared_bytes: Option<u64>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunList {
    pub runs: Vec<Run>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunDelete {
    pub ids: Vec<String>,
}
impl RunDelete {
    pub fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            (1..=256).contains(&self.ids.len()),
            "select 1-256 runs to delete"
        );
        for id in &self.ids {
            crate::ensure_asset_id(id)?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "tests/run_tests.rs"]
mod tests;
