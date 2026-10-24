use crate::{WorkerStatus, actor_state::ActorControl};
use firemage_mount_sync::Coordinator;
use firemage_mount_types::{IssueSide, MountIssueResolution, MountIssueWatch, RelativePath};
use std::{collections::BTreeSet, io};

pub(crate) struct RegisteredWatch {
    watch: MountIssueWatch,
    digest: String,
}

pub(crate) fn register(
    actor: &ActorControl,
    status: &WorkerStatus,
    id: String,
    watch: MountIssueWatch,
) -> io::Result<()> {
    watch.ensure_valid().map_err(io::Error::other)?;
    if id.is_empty() || id.len() > 128 || !status.attachment_states.contains_key(&id) {
        return Err(io::Error::other("diagnostic attachment unavailable"));
    }
    let mut watches = actor
        .diagnostic_watches
        .lock()
        .map_err(|_| io::Error::other("diagnostic watches poisoned"))?;
    watches.retain(|id, _| status.attachment_states.contains_key(id));
    if watches.get(&id).map(|registered| &registered.watch) != Some(&watch) {
        watches.insert(
            id,
            RegisteredWatch {
                digest: watch.digest(),
                watch,
            },
        );
    }
    Ok(())
}

pub(crate) fn decorate(status: &mut WorkerStatus, actor: &ActorControl) {
    if let Ok(mut watches) = actor.diagnostic_watches.lock() {
        watches.retain(|id, _| status.attachment_states.contains_key(id));
        for (id, diagnostic) in &mut status.diagnostics {
            diagnostic.watched_issue_set =
                watches.get(id).map(|registered| registered.digest.clone());
        }
    }
}

pub(crate) fn resolution(
    actor: Option<&ActorControl>,
    id: &str,
    source: &[RelativePath],
    guest: &[RelativePath],
    coordinator: &Coordinator,
) -> Option<MountIssueResolution> {
    let watch = if let Some(actor) = actor {
        actor
            .diagnostic_watches
            .lock()
            .ok()?
            .get(id)
            .map(|registered| registered.watch.clone())
            .unwrap_or_default()
    } else {
        MountIssueWatch::default()
    };
    let all_clear = source.is_empty() && guest.is_empty() && !coordinator.is_deferred();
    let (source, guest): (BTreeSet<_>, BTreeSet<_>) = if watch.issues.is_empty() {
        (Default::default(), Default::default())
    } else {
        (
            source.iter().map(RelativePath::as_bytes).collect(),
            guest.iter().map(RelativePath::as_bytes).collect(),
        )
    };
    let mut resolved_mask = 0;
    for (index, issue) in watch.issues.iter().enumerate() {
        let skipped = match issue.side {
            IssueSide::Source => &source,
            IssueSide::Guest => &guest,
        };
        let bytes = issue.path.as_bytes();
        let covered = skipped.contains(bytes)
            || bytes
                .iter()
                .enumerate()
                .any(|(index, byte)| *byte == b'/' && skipped.contains(&bytes[..index]));
        if !covered && !coordinator.is_deferred_path(&issue.path) {
            resolved_mask |= 1 << index;
        }
    }
    Some(MountIssueResolution {
        watch_id: watch.digest(),
        resolved_mask,
        all_clear,
    })
}
