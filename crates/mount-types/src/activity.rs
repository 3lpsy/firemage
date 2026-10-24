use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SyncPhase {
    #[default]
    Preparing,
    ScanningSource,
    ScanningGuest,
    Planning,
    Staging,
    Applying,
    Committing,
    Complete,
}

/// Counters measure work performed in this pass, including repeated reads after a race.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SyncActivity {
    pub phase: SyncPhase,
    pub entries_scanned: u64,
    pub bytes_hashed: u64,
    pub bytes_staged: u64,
    pub bytes_transferred: u64,
    pub operations_completed: u64,
    pub operations_total: Option<u64>,
    pub elapsed_ms: u64,
    pub budget_remaining_ms: u64,
    #[serde(default, skip_serializing_if = "SyncMetrics::is_empty")]
    pub metrics: SyncMetrics,
}

/// Coordinator-local counters. Phase times include I/O and rate-limit waits.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SyncMetrics {
    pub phase_ns: std::collections::BTreeMap<SyncPhase, u64>,
    pub throttle_ns: u64,
    pub transport_bytes: u64,
    pub recovery_bytes_verified: u64,
    pub staging_bytes_total: u64,
    pub staging_bytes_ready: u64,
    pub object_directory_flushes: u64,
    #[serde(skip_serializing_if = "is_zero")]
    pub destination_batch_operations: u64,
    #[serde(skip_serializing_if = "is_zero")]
    pub destination_batch_parent_flushes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_durable_effect_ns: Option<u64>,
    #[serde(skip_serializing_if = "is_zero")]
    pub recovery_packs_created: u64,
    #[serde(skip_serializing_if = "is_zero")]
    pub recovery_pack_members: u64,
    #[serde(skip_serializing_if = "is_zero")]
    pub recovery_pack_file_flushes: u64,
    #[serde(skip_serializing_if = "is_zero")]
    pub recovery_pack_evacuated_bytes: u64,
    #[serde(skip_serializing_if = "is_zero")]
    pub recovery_store_bytes: u64,
}

impl SyncMetrics {
    pub fn is_empty(&self) -> bool {
        self.phase_ns.is_empty()
            && self.throttle_ns == 0
            && self.transport_bytes == 0
            && self.recovery_bytes_verified == 0
            && self.staging_bytes_total == 0
            && self.staging_bytes_ready == 0
            && self.object_directory_flushes == 0
            && self.destination_batch_operations == 0
            && self.destination_batch_parent_flushes == 0
            && self.first_durable_effect_ns.is_none()
            && self.recovery_packs_created == 0
            && self.recovery_pack_members == 0
            && self.recovery_pack_file_flushes == 0
            && self.recovery_pack_evacuated_bytes == 0
            && self.recovery_store_bytes == 0
    }
}

fn is_zero(value: &u64) -> bool {
    *value == 0
}
