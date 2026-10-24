use crate::{WorkerStatus, actor_state::ActorControl, service::Service};
use firemage_mount_types::{IssueSide, MountDiagnosticSnapshot, MountFileIssue, ScanIssue};

pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u64::MAX as u128) as u64
}
pub(crate) fn bounded(text: &str, maximum: usize) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .scan(0usize, |bytes, c| {
            *bytes += c.len_utf8();
            (*bytes <= maximum).then_some(c)
        })
        .collect()
}
fn display_path(path: &firemage_mount_types::RelativePath) -> String {
    MountFileIssue::display_path(path)
}
fn issues(side: IssueSide, values: &[ScanIssue]) -> impl Iterator<Item = MountFileIssue> + '_ {
    values.iter().map(move |issue| MountFileIssue {
        side,
        path: display_path(&issue.path),
        full_path: Some(issue.path.clone()),
        code: issue.code,
        message: bounded(&issue.message, 256),
    })
}
impl Service {
    pub(crate) fn record_scan_diagnostics(&mut self, id: &str, complete: bool) {
        let Some(attachment) = self.attachments.get_mut(id) else {
            return;
        };
        let source = self
            .source
            .as_ref()
            .map_or(&[][..], |source| source.scan_issues());
        let guest = attachment.endpoint.scan_issues();
        let deferred = self.coordinator.deferred_issues();
        let deferred_issues = deferred.iter().map(|(side, issue)| MountFileIssue {
            side: match side {
                firemage_mount_sync::Side::Source => IssueSide::Source,
                firemage_mount_sync::Side::Guest => IssueSide::Guest,
            },
            path: display_path(&issue.path),
            full_path: Some(issue.path.clone()),
            code: issue.code,
            message: bounded(&issue.message, 256),
        });
        attachment.diagnostic = MountDiagnosticSnapshot {
            observed_at_ms: now_ms(),
            activity: self
                .coordinator
                .operation_context()
                .and_then(|context| context.activity().ok()),
            error: attachment.error.clone().or_else(|| {
                (!complete)
                    .then(|| attachment.diagnostic.error.clone())
                    .flatten()
            }),
            issues: deferred_issues
                .chain(issues(IssueSide::Source, source))
                .chain(issues(IssueSide::Guest, guest))
                .take(4)
                .collect(),
            issues_truncated: source
                .len()
                .saturating_add(guest.len())
                .saturating_add(deferred.len())
                > 4
                || source
                    .iter()
                    .chain(guest)
                    .chain(deferred.iter().map(|(_, issue)| issue))
                    .any(|issue| issue.path.to_string().len() > 256 || issue.message.len() > 256),
            scan_complete: complete,
            watched_issue_set: None,
            issue_resolution: complete
                .then(|| {
                    crate::diagnostic_watch::resolution(
                        self.actor.as_deref(),
                        id,
                        self.source
                            .as_ref()
                            .map_or(&[][..], |source| source.skipped()),
                        attachment.endpoint.skipped(),
                        &self.coordinator,
                    )
                })
                .flatten(),
        };
        // A poisoned watch lock cannot turn a new snapshot into legacy absence proof.
        if complete && attachment.diagnostic.issue_resolution.is_none() {
            attachment.diagnostic.scan_complete = false;
        }
    }
}
use firemage_mount_sync::Endpoint;

/// The pump reads shared counters while the data actor owns blocking filesystem work.
pub(crate) fn active_status(status: &WorkerStatus, actor: &ActorControl) -> WorkerStatus {
    let mut status = status.clone();
    crate::diagnostic_watch::decorate(&mut status, actor);
    if let Ok(active) = actor.active.lock()
        && let Some(active) = active.as_ref()
    {
        status.active_attachment = active.attachment.clone();
        status.activity = active.context.activity().ok();
        if let Some(id) = &active.attachment {
            let diagnostic = status.diagnostics.entry(id.clone()).or_default();
            diagnostic.activity = status.activity.clone();
            diagnostic.observed_at_ms = now_ms();
            diagnostic.scan_complete = false;
            diagnostic.issue_resolution = None;
        }
    }
    let count = status.attachments;
    for diagnostic in status.diagnostics.values_mut() {
        *diagnostic = bounded_snapshot(std::mem::take(diagnostic), count);
    }
    status
}

pub(crate) fn bounded_snapshot(
    mut snapshot: MountDiagnosticSnapshot,
    attachments: usize,
) -> MountDiagnosticSnapshot {
    let budget = (128 * 1024usize / attachments.max(1)).saturating_sub(256);
    snapshot.error = snapshot.error.map(|error| bounded(&error, 256));
    while serde_json::to_vec(&snapshot).map_or(true, |bytes| bytes.len() > budget) {
        if snapshot.issues.pop().is_some() {
            snapshot.issues_truncated = true;
        } else {
            snapshot.activity = None;
            break;
        }
    }
    snapshot
}
