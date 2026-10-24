use firemage_mount_types::{
    MountDiagnosticSnapshot, MountDiagnostics, MountIssueWatch, RetainedMountIssue,
};

pub(super) fn merge(value: &mut MountDiagnostics, snapshot: &MountDiagnosticSnapshot) {
    if snapshot.observed_at_ms <= value.current.observed_at_ms {
        return;
    }
    let now = snapshot.observed_at_ms;
    let watch = MountIssueWatch::from_retained(&value.retained);
    let matching = snapshot
        .issue_resolution
        .as_ref()
        .is_some_and(|proof| proof.is_for(&watch));
    if snapshot.scan_complete {
        for issue in &mut value.retained {
            let resolved = match &snapshot.issue_resolution {
                Some(proof) if proof.all_clear => true,
                Some(proof) if matching => issue.issue.identity().is_some_and(|identity| {
                    watch
                        .issues
                        .iter()
                        .position(|watched| watched == &identity)
                        .is_some_and(|index| proof.resolved_mask & (1 << index) != 0)
                }),
                Some(_) => false,
                None => {
                    !snapshot.issues_truncated
                        && !snapshot
                            .issues
                            .iter()
                            .any(|current| current.is_same_issue(&issue.issue))
                }
            };
            if issue.resolved_at_ms.is_none() && resolved {
                issue.resolved_at_ms = Some(now);
            }
        }
    }
    for issue in &snapshot.issues {
        if let Some(retained) = value
            .retained
            .iter_mut()
            .find(|entry| entry.issue.is_same_issue(issue))
        {
            retained.issue = issue.clone();
            retained.last_seen_ms = now;
            retained.resolved_at_ms = None;
        } else {
            value.retained.push(RetainedMountIssue {
                issue: issue.clone(),
                first_seen_ms: now,
                last_seen_ms: now,
                resolved_at_ms: None,
            });
        }
    }
    let previous_activity = value.current.activity.clone();
    let previous_error = value.current.error.clone();
    value.current = snapshot.clone();
    if value.current.activity.is_none() {
        value.current.activity = previous_activity;
    }
    if !snapshot.scan_complete && snapshot.error.is_none() {
        value.current.error = previous_error;
    }
    bound(value);
}

fn bound(value: &mut MountDiagnostics) {
    while value.retained.len() > 32
        || serde_json::to_vec(value).is_ok_and(|bytes| bytes.len() > 64 * 1024)
    {
        if value.retained.is_empty() {
            break;
        }
        let oldest = value
            .retained
            .iter()
            .position(|entry| entry.resolved_at_ms.is_some())
            .unwrap_or(0);
        value.retained.remove(oldest);
        value.retained_truncated = true;
    }
}

pub(super) fn is_unchanged(
    snapshot: &MountDiagnosticSnapshot,
    previous: &MountDiagnosticSnapshot,
) -> bool {
    snapshot.error == previous.error
        && snapshot.issues == previous.issues
        && snapshot.issues_truncated == previous.issues_truncated
        && snapshot.scan_complete == previous.scan_complete
        && snapshot.issue_resolution == previous.issue_resolution
        && snapshot.watched_issue_set == previous.watched_issue_set
}
