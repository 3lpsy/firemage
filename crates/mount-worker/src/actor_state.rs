use crate::control::{Command, Reply, WorkerStatus};
use firemage_mount_sync::OperationContext;
use firemage_mount_types::SyncOperation;
use std::{
    collections::{BTreeMap, VecDeque},
    io,
    os::fd::OwnedFd,
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(tag = "state", rename_all = "kebab-case", deny_unknown_fields)]
pub enum SyncResult {
    /// Paused after saving progress so another attachment can run.
    Yielded,
    Committed {
        revision: u64,
    },
    Failed {
        failure: crate::WorkerFailure,
    },
    Deferred {
        reason: crate::AdmissionReason,
    },
}
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub enum CommandResult {
    Done,
    Failed { failure: crate::WorkerFailure },
    Deferred { reason: crate::AdmissionReason },
}
pub(crate) struct Job {
    pub(crate) command: Command,
    pub(crate) fd: Option<OwnedFd>,
    pub(crate) operation: Option<SyncOperation>,
    pub(crate) key: String,
    pub(crate) timeout: Option<Duration>,
    pub(crate) admitted: Instant,
    pub(crate) preemptible: bool,
}
#[derive(Default)]
pub(crate) struct ActorControl {
    pub active: Mutex<Option<ActiveWork>>,
    pub source_epoch: AtomicU64,
    pub retired: Mutex<std::collections::BTreeSet<String>>,
    pub diagnostic_watches: Mutex<BTreeMap<String, crate::diagnostic_watch::RegisteredWatch>>,
}
pub(crate) struct ActiveWork {
    pub key: String,
    pub context: OperationContext,
    pub preemptible: bool,
    pub started: Instant,
    pub attachment: Option<String>,
    pub source_epoch: u64,
}
pub(crate) struct Queue {
    pub(crate) jobs: VecDeque<Job>,
    pub(crate) busy: bool,
    pub(crate) stopped: bool,
    pub(crate) canceled: std::collections::BTreeSet<String>,
}
pub(crate) struct Completion {
    pub(crate) key: String,
    pub(crate) reply: Reply,
    pub(crate) status: WorkerStatus,
}

pub(crate) fn admit(
    queue: &Mutex<Queue>,
    actor: &ActorControl,
    operations: &mut BTreeMap<String, Option<Reply>>,
    job: Job,
    capacity: usize,
    blocking: bool,
) -> io::Result<Reply> {
    let mut queue = queue
        .lock()
        .map_err(|_| io::Error::other("mount queue poisoned"))?;
    if operations.contains_key(&job.key) {
        return Ok(Reply::Admitted { key: job.key });
    }
    if !matches!(
        job.command,
        Command::Attach { .. } | Command::Detach { .. } | Command::RenewGeneration { .. }
    ) && attachment(&job.command).is_some_and(|id| {
        actor
            .retired
            .lock()
            .is_ok_and(|retired| retired.contains(&id))
    }) {
        return Ok(Reply::Deferred(crate::AdmissionReason::Revoked));
    }
    // Completed explicit operations remain pollable; cap them before admitting more work.
    let revocation = is_revocation(&job.command);
    let reserved = capacity.saturating_mul(2).saturating_add(2);
    let revocations = queue
        .jobs
        .iter()
        .filter(|pending| is_revocation(&pending.command))
        .count();
    if (!revocation
        && (queue.jobs.len() - revocations >= capacity || operations.len() >= capacity * 8 + 32))
        || (revocation && (revocations >= reserved || operations.len() >= capacity * 10 + 34))
    {
        return Ok(Reply::Deferred(crate::AdmissionReason::QueueFull));
    }
    if let Command::Sync { id, .. } = &job.command
        && queue.jobs.iter().any(
            |pending| matches!(&pending.command, Command::Sync { id: other, .. } if id == other),
        )
    {
        return Ok(Reply::Deferred(
            crate::AdmissionReason::PendingSynchronization,
        ));
    }
    if revocation {
        queue.jobs.retain(|pending| {
            if is_superseded(
                &job.command,
                &pending.command,
                actor.source_epoch.load(Ordering::Acquire),
            ) {
                operations.insert(
                    pending.key.clone(),
                    Some(Reply::Deferred(crate::AdmissionReason::Revoked)),
                );
                false
            } else {
                true
            }
        });
    }
    let key = job.key.clone();
    operations.insert(key.clone(), None);
    if blocking {
        if let Ok(current) = actor.active.lock()
            && let Some(current) = &*current
        {
            let retiring = match &job.command {
                Command::Detach { id } => current.attachment.as_ref() == Some(id),
                Command::DisconnectSource { epoch } => current.source_epoch <= *epoch,
                _ => false,
            };
            if retiring {
                current.context.cancel();
            } else if current.preemptible {
                current.context.request_yield();
            }
        }
        // A replacement must wait for already acknowledged detach cleanup.
        let position = if revocation {
            0
        } else {
            queue
                .jobs
                .iter()
                .rposition(|pending| is_revocation(&pending.command))
                .map_or(0, |index| index + 1)
        };
        queue.jobs.insert(position, job);
    } else {
        queue.jobs.push_back(job);
    }
    Ok(Reply::Admitted { key })
}
/// A lone attachment can finish its scan and transfer; time slices serve queued work or peers.
pub(crate) fn yield_to_waiting_work(
    queue: &Mutex<Queue>,
    actor: &ActorControl,
    attachments: usize,
) {
    let Ok(queue) = queue.lock() else { return };
    if attachments <= 1 && queue.jobs.is_empty() {
        return;
    }
    if let Ok(active) = actor.active.lock()
        && let Some(active) = &*active
        && active.preemptible
        && active.started.elapsed() >= Duration::from_secs(30)
    {
        active.context.request_yield();
    }
}

pub(crate) fn is_revocation(command: &Command) -> bool {
    matches!(
        command,
        Command::Detach { .. } | Command::DisconnectSource { .. }
    )
}
pub(crate) fn attachment(command: &Command) -> Option<String> {
    match command {
        Command::Attach { id, .. }
        | Command::Sync { id, .. }
        | Command::FreezeSync { id }
        | Command::Barrier { id, .. }
        | Command::Forget { id }
        | Command::RenewGeneration { id, .. } => Some(id.clone()),
        _ => None,
    }
}
fn is_superseded(retiring: &Command, pending: &Command, source_epoch: u64) -> bool {
    match retiring {
        Command::Detach { id } => attachment(pending).as_ref() == Some(id),
        Command::DisconnectSource { epoch } => {
            matches!(pending,
            Command::Source { epoch: pending_epoch, .. } if pending_epoch <= epoch)
                || (*epoch >= source_epoch
                    && matches!(pending, Command::Sync { .. } | Command::FreezeSync { .. }))
        }
        _ => false,
    }
}
#[cfg(test)]
#[path = "tests/admission_tests.rs"]
mod tests;

pub(crate) fn stop(queue: &Mutex<Queue>, actor: &ActorControl) {
    if let Ok(mut queue) = queue.lock() {
        queue.stopped = true;
        queue.jobs.clear();
    }
    if let Ok(active) = actor.active.lock()
        && let Some(active) = &*active
    {
        active.context.cancel();
    }
}

pub(crate) fn cancel(
    queue: &Mutex<Queue>,
    actor: &ActorControl,
    operations: &mut BTreeMap<String, Option<Reply>>,
    operation_id: String,
) -> io::Result<Reply> {
    let Some(completion) = operations.get_mut(&operation_id) else {
        return Ok(Reply::Error("unknown mount sync operation".into()));
    };
    let mut queue = queue
        .lock()
        .map_err(|_| io::Error::other("mount queue poisoned"))?;
    let before = queue.jobs.len();
    queue.jobs.retain(|job| job.key != operation_id);
    if queue.jobs.len() != before {
        *completion = Some(Reply::Error(
            "mount sync operation canceled before execution".into(),
        ));
    } else if completion.is_none() {
        queue.canceled.insert(operation_id.clone());
        if let Ok(current) = actor.active.lock()
            && let Some(current) = &*current
            && current.key == operation_id
        {
            current.context.cancel();
        }
    }
    Ok(Reply::Done)
}
