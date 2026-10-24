use firemage_mount_types::{Entry, RelativePath};
use serde::{Deserialize, Serialize};

pub const PORT: u32 = 1025;
pub const VERSION: u32 = 4;
pub const DIAGNOSTIC_VERSION: u32 = 3;
pub const PREVIOUS_VERSION: u32 = 2;
pub const LEGACY_VERSION: u32 = 1;
pub const MAX_CONTROL: usize = 256 * 1024;
pub const MAX_CHUNK: usize = 256 * 1024;

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BarrierAction {
    Ready,
    Freeze,
    Thaw,
    StatusFrozen,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Request {
    Hello {
        version: u32,
        epoch: u64,
        attachment_id: String,
        max_frame_bytes: usize,
        #[serde(default, skip_serializing_if = "is_false")]
        ordered_ignores: bool,
    },
    IsDirty,
    Scan,
    ScanCached,
    BeginSync {
        operation: firemage_mount_types::SyncOperation,
    },
    ReportCommitted {
        ticket: firemage_mount_types::SyncTicket,
        revision: u64,
    },
    Read {
        path: RelativePath,
        expected: Entry,
    },
    Apply {
        path: RelativePath,
        expected: Option<Entry>,
        desired: Entry,
    },
    ApplyBatch {
        entries: Vec<firemage_mount_sync::BatchEntry>,
    },
    Remove {
        path: RelativePath,
        expected: Entry,
    },
    Barrier {
        action: BarrierAction,
    },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Response {
    Hello {
        version: u32,
        epoch: u64,
        max_frame_bytes: usize,
        /// Identifies the served tree; a replaced tree starts over as a first attachment.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        identity: Option<String>,
        #[serde(default, skip_serializing_if = "is_false")]
        ordered_ignores: bool,
    },
    Entry {
        path: RelativePath,
        entry: Entry,
    },
    /// A visible parent directory contains children excluded by the peer's ignore rules.
    RetainedDirectory {
        path: RelativePath,
    },
    /// Follows a scan's entries: a path present but never synchronized, such as a socket.
    Skipped {
        path: RelativePath,
    },
    /// A skipped observation preserves prior comparison facts until an authoritative scan.
    Deferred {
        path: RelativePath,
    },
    Activity {
        activity: firemage_mount_types::SyncActivity,
    },
    ScanIssue {
        issue: firemage_mount_types::ScanIssue,
    },
    Dirty {
        changed: bool,
    },
    Work {
        entries: u64,
        bytes: u64,
    },
    SyncTicket {
        ticket: firemage_mount_types::SyncTicket,
    },
    Applied {
        entry: Entry,
    },
    BatchApplied {
        index: usize,
        entry: Entry,
    },
    BatchDone {
        count: usize,
        parent_flushes: Option<u64>,
    },
    Done,
    Frozen {
        frozen: bool,
    },
    Error {
        message: String,
    },
    Failure {
        code: FailureCode,
        message: String,
    },
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FailureCode {
    Changed,
    DirectoryNotEmpty,
    Failed,
    BudgetExhausted,
}

fn is_false(value: &bool) -> bool {
    !value
}
