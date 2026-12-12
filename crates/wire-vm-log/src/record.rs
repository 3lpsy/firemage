use crate::{VmLogLevel, VmLogSource};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// One stored event. `seq` increases per VM and survives clears, so it is a stable cursor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VmLogRecord {
    pub seq: u64,
    /// Milliseconds since the epoch.
    pub at: i64,
    pub level: VmLogLevel,
    pub source: VmLogSource,
    pub message: String,
    /// Key fields of the event and the spans it ran in, already scrubbed.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fields: BTreeMap<String, String>,
}

impl VmLogRecord {
    /// Case-insensitive substring match over the message and field values; `needle` is lowercase.
    pub fn is_text_match(&self, needle: &str) -> bool {
        needle.is_empty()
            || self.message.to_lowercase().contains(needle)
            || self
                .fields
                .values()
                .any(|value| value.to_lowercase().contains(needle))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VmLogPage {
    pub records: Vec<VmLogRecord>,
    /// Cursor for the next page in the same order: `after=` ascending, `before=` descending.
    pub next: Option<u64>,
    /// Bytes stored for this VM, and the cap rotation keeps it under.
    pub bytes: u64,
    pub cap: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VmLogClear {
    /// Bytes the clear removed.
    pub removed: u64,
}

/// Counts behind the filter bar: `by_source` ignores the source filter and `by_level` the
/// level filter, so each menu shows what choosing it would add. Cursors and limit are ignored.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VmLogSummary {
    /// Records matching every filter.
    pub total: u64,
    pub by_source: BTreeMap<VmLogSource, u64>,
    pub by_level: BTreeMap<VmLogLevel, u64>,
    /// Oldest and newest matching record, milliseconds since the epoch.
    pub first_at: Option<i64>,
    pub last_at: Option<i64>,
    pub bytes: u64,
    pub cap: u64,
}
