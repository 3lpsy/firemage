use crate::guest_control::MountRunIdentity;
use firemage_guest_control_protocol::Binding;
use firemage_mount_types::MountErrorCode;
use firemage_mount_worker::WorkerClient;
use firemage_orm::vms;
use firemage_wire::VmSpec;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    sync::{mpsc, watch},
    task::JoinHandle,
    time::Instant,
};
use tokio_util::sync::CancellationToken;

pub(crate) type StartTokens = Arc<Mutex<BTreeMap<String, CancellationToken>>>;
pub(crate) type Supervisors = Arc<Mutex<BTreeMap<String, Arc<Supervisor>>>>;

pub(crate) struct Supervisor {
    pub run: MountRunIdentity,
    pub cancelled: CancellationToken,
    pub commands: mpsc::Sender<Vec<Work>>,
    pub states: watch::Receiver<BTreeMap<String, (String, Outcome)>>,
    pub task: tokio::sync::Mutex<Option<JoinHandle<anyhow::Result<()>>>>,
    pub bindings: Mutex<BTreeMap<String, CancellationToken>>,
    pub admitted: Mutex<BTreeSet<String>>,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct PassOptions {
    pub restore: bool,
    pub deadline: Option<Instant>,
    pub allow_stopping: bool,
}

#[derive(Clone)]
pub(crate) struct Work {
    pub row: vms::Model,
    pub spec: VmSpec,
    pub run: MountRunIdentity,
    pub binding: Binding,
    pub restore: bool,
    pub reset_baseline: bool,
    pub blocking: bool,
    pub deadline: Option<Instant>,
    pub allow_stopping: bool,
    pub request: String,
    pub cancelled: CancellationToken,
}
impl Work {
    pub fn id(&self) -> &str {
        &self.binding.config.attachment.mount_id
    }
    pub fn timeout(&self) -> Duration {
        self.deadline.map_or(Duration::ZERO, |deadline| {
            deadline.saturating_duration_since(Instant::now())
        })
    }
    pub fn is_equal(&self, other: &Self) -> bool {
        self.is_same_binding(other) && self.request == other.request
    }
    pub fn is_same_binding(&self, other: &Self) -> bool {
        self.run.run_token == other.run.run_token && self.binding == other.binding
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Outcome {
    Pending,
    Committed,
    Failed(MountErrorCode),
}

pub(super) struct Inflight {
    pub client: WorkerClient,
    pub operation: String,
}

pub(super) struct Entry {
    pub work: Work,
    pub outcome: Outcome,
    pub queued: bool,
    pub next: Instant,
    pub failures: u32,
    pub active: Option<Inflight>,
}
impl Entry {
    pub fn new(work: Work) -> Self {
        Self {
            work,
            outcome: Outcome::Pending,
            queued: false,
            next: Instant::now(),
            failures: 0,
            active: None,
        }
    }
    // Same-binding replacement waits for outstanding setup before scheduling another reset.
    pub fn replacement(work: Work, previous: Option<&Self>) -> Self {
        let mut entry = Self::new(work);
        if let Some(previous) =
            previous.filter(|previous| previous.work.is_same_binding(&entry.work))
        {
            entry.work.reset_baseline &= previous.work.reset_baseline;
            entry.queued = previous.queued;
        }
        entry
    }
    pub fn retry(&mut self, code: MountErrorCode) {
        self.outcome = Outcome::Failed(code);
        self.queued = false;
        self.active = None;
        self.failures = self.failures.saturating_add(1);
        self.next = Instant::now()
            + Duration::from_secs((5_u64 << self.failures.saturating_sub(1).min(6)).min(300));
    }
    pub fn is_retryable(&self) -> bool {
        matches!(
            self.outcome,
            Outcome::Pending
                | Outcome::Failed(MountErrorCode::SourceUnavailable | MountErrorCode::SyncRetrying)
        )
    }
}
