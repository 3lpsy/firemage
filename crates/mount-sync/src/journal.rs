use crate::Baseline;
use crate::storage::{journal_cap, read_json, write_json};
use firemage_mount_types::{Digest, EntryKind, Limits, Manifest, RelativePath, Revision};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::Path;

/// Shared coordinator state. Per-attachment baselines live in `baselines/`.
#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Journal {
    #[serde(default)]
    pub settled: BTreeMap<String, crate::progress::Marker>,
    #[serde(default)]
    pub staging: BTreeMap<String, crate::staging_pins::StagingPins>,
    pub revision: Revision,
    /// Paths whose latest accepted change came from a VM, by attachment id.
    #[serde(default)]
    pub origins: BTreeMap<RelativePath, String>,
    #[serde(default)]
    pub source_head: Manifest,
    /// Only journals written before baselines moved to their own files carry this.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub baselines: BTreeMap<String, Baseline>,
    #[serde(default)]
    pub pending: Option<PendingTransaction>,
    #[serde(default)]
    pub expired: BTreeSet<String>,
    /// Identity of the source tree the baselines describe, for sources that report one.
    #[serde(default)]
    pub source_identity: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct PendingTransaction {
    pub revision: Revision,
    pub attachment: String,
    #[serde(default)]
    pub progress_digest: Option<Digest>,
    /// Content the transaction may still apply stays pinned until it commits.
    #[serde(default)]
    pub pinned: BTreeSet<Digest>,
    /// Older versions pinned the whole desired tree instead.
    #[serde(default, skip_serializing_if = "Manifest::is_empty")]
    pub desired: Manifest,
}

impl PendingTransaction {
    pub fn new(revision: Revision, attachment: &str, trees: &[&Manifest]) -> Self {
        let pinned = trees
            .iter()
            .flat_map(|tree| tree.values())
            .filter_map(|entry| match entry.kind {
                EntryKind::File { digest, .. } => Some(digest),
                _ => None,
            })
            .collect();
        Self {
            revision,
            attachment: attachment.into(),
            progress_digest: None,
            pinned,
            desired: Manifest::new(),
        }
    }
}

impl Journal {
    pub fn load(root: &Path, limits: &Limits) -> io::Result<Self> {
        Ok(read_json(&root.join("journal.json"), journal_cap(limits))?.unwrap_or_default())
    }
    pub fn persist(&self, root: &Path, limits: &Limits) -> io::Result<()> {
        write_json(&root.join("journal.json"), self, journal_cap(limits))
    }
}
