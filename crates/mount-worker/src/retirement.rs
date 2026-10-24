use crate::{
    actor_state::{ActorControl, Job, Queue, attachment},
    control::{Command, Reply, WorkerStatus},
};
use std::{collections::BTreeMap, io, sync::Mutex, time::Instant};

/// Retire an idle attachment under the same gate that starts actor work.
pub(crate) fn retire_idle(
    id: &str,
    key: String,
    queue: &Mutex<Queue>,
    actor: &ActorControl,
    operations: &mut BTreeMap<String, Option<Reply>>,
) -> io::Result<bool> {
    let mut queue = queue
        .lock()
        .map_err(|_| io::Error::other("mount queue poisoned"))?;
    let active = actor
        .active
        .lock()
        .map_err(|_| io::Error::other("mount actor poisoned"))?;
    if active
        .as_ref()
        .is_some_and(|active| active.attachment.as_deref() == Some(id))
    {
        return Ok(false);
    }
    let mut retired = actor
        .retired
        .lock()
        .map_err(|_| io::Error::other("mount retirement poisoned"))?;
    if !retired.insert(id.into()) {
        return Ok(true);
    }
    queue.jobs.retain(|pending| {
        if attachment(&pending.command).as_deref() == Some(id) {
            operations.insert(
                pending.key.clone(),
                Some(Reply::Deferred(crate::AdmissionReason::Revoked)),
            );
            false
        } else {
            true
        }
    });
    // Descriptor disposal can wait for the sibling; the retired binding cannot start work.
    queue.jobs.push_front(Job {
        command: Command::Detach { id: id.into() },
        fd: None,
        operation: None,
        key: format!("retired/{key}"),
        timeout: None,
        admitted: Instant::now(),
        preemptible: false,
    });
    Ok(true)
}

pub(crate) fn filter_status(status: &mut WorkerStatus, actor: &ActorControl) {
    let Ok(retired) = actor.retired.lock() else {
        return;
    };
    for id in retired.iter() {
        status.attachment_states.remove(id);
        status.diagnostics.remove(id);
        status.attachment_errors.remove(id);
        status.failed_attachments.retain(|failed| failed != id);
    }
    status.attachments = status.attachment_states.len();
}
