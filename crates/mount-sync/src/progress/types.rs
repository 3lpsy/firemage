use crate::{Baseline, Decision, Side};
use firemage_mount_types::{Digest, Entry, Manifest, RelativePath};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) type Facts = BTreeMap<RelativePath, Option<Entry>>;
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Observation {
    pub side: Side,
    pub path: RelativePath,
    pub entry: Option<Entry>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Mutation {
    pub side: Side,
    pub path: RelativePath,
    pub expected: Option<Entry>,
    pub desired: Option<Entry>,
    pub supplier: Option<Observation>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ActivePlan {
    pub version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_topology: Option<crate::SourceTopology>,
    pub attachment: String,
    pub source_identity: Option<String>,
    pub guest_identity: Option<String>,
    pub generation: u64,
    pub epoch: u64,
    pub prior_revision: u64,
    pub revision: u64,
    pub baseline: Option<Baseline>,
    pub source: Manifest,
    pub guest: Manifest,
    pub desired_source: Manifest,
    pub desired_guest: Manifest,
    pub decisions: Vec<Decision>,
    pub operations: Vec<Mutation>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) enum Event {
    Intent { index: usize },
    Accepted { index: usize, entry: Option<Entry> },
    Skipped { index: usize },
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Marker {
    pub digest: Digest,
    pub sequence: u64,
    pub revision: u64,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct OwnerProgress {
    pub attachment: String,
    pub source_identity: Option<String>,
    pub guest_identity: Option<String>,
    pub generation: u64,
    pub marker: Marker,
    pub source: Facts,
    pub guest: Facts,
    pub pins: BTreeSet<Digest>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uncertain: Option<Mutation>,
    #[serde(default)]
    pub uncertain_batch: Vec<Mutation>,
    #[serde(default)]
    pub legacy_guest: bool,
}
pub(crate) struct ActiveProgress {
    pub plan: ActivePlan,
    pub digest: Digest,
    pub events: Vec<Event>,
    pub bytes: u64,
    pub log: std::fs::File,
    pub(super) groups: super::group::Groups,
    pub(super) cursor: super::group::Cursor,
    pub poisoned: bool,
    pub failed_flush: bool,
    pub durable: usize,
    #[cfg(test)]
    pub barriers: usize,
    #[cfg(test)]
    pub(super) fault: Option<super::append::Fault>,
}
