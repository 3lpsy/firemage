use serde::Serialize;
use serde_json::{Value, json};
use std::path::Path;

pub const MIB: u64 = 1024 * 1024;

/// One workload of the versioned full-v1 matrix; its fields are the case's reported metadata.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Case {
    pub name: String,
    pub family: &'static str,
    pub mode: &'static str,
    pub direction: &'static str,
    pub variant: &'static str,
    pub count: u64,
    pub size: u64,
    pub attachments: u64,
    pub policy: &'static str,
    pub pairs: u64,
    pub high_rate: bool,
    pub timeout: u64,
}

impl Case {
    pub fn new(name: impl Into<String>, family: &'static str) -> Self {
        Self {
            name: name.into(),
            family,
            mode: "protocol",
            direction: "host-to-vm",
            variant: "",
            count: 64,
            size: 4096,
            attachments: 1,
            policy: "host-wins",
            pairs: 3,
            high_rate: false,
            timeout: 600,
        }
    }

    pub fn limits(&self) -> Value {
        let rate = if self.high_rate { 1024 * MIB } else { 16 * MIB };
        let file = if self.family == "special" {
            16 * MIB
        } else {
            4 * 1024 * MIB
        };
        json!({"max_entries": 100000, "max_file_bytes": file, "max_total_bytes": 32 * 1024 * MIB,
               "max_baseline_revisions": 256, "max_frame_bytes": MIB, "max_streams": 8,
               "max_bytes_per_second": rate})
    }

    pub fn max_file_bytes(&self) -> u64 {
        if self.family == "special" {
            16 * MIB
        } else {
            4 * 1024 * MIB
        }
    }

    /// The probe's session configuration for this case at `root`.
    pub fn config(&self, root: &Path) -> Value {
        let ignore: &[&str] = if self.variant == "ignored-churn" {
            &["ignored"]
        } else {
            &[]
        };
        json!({"schema": 1, "root": root.to_string_lossy(), "mode": self.mode,
               "direction": self.direction, "conflict_policy": self.policy,
               "limits": self.limits(), "attachments": self.attachments, "include": ["**"],
               "ignore": ignore, "permissions": {"xattrs": ["user.firemage-bench"]}})
    }

    pub fn metadata(&self) -> serde_json::Result<Value> {
        serde_json::to_value(self)
    }
}
