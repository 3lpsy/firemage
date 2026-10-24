use firemage_mount_types::{MountDiagnosticSnapshot, MountDiagnostics};

/// Resolution evidence belongs to worker control and persistence, not the public API.
pub(crate) fn clear_resolution_metadata(snapshot: &mut MountDiagnosticSnapshot) {
    snapshot.watched_issue_set = None;
    snapshot.issue_resolution = None;
    for issue in &mut snapshot.issues {
        issue.full_path = None;
    }
}

pub(super) fn public_diagnostics(mut value: MountDiagnostics) -> MountDiagnostics {
    clear_resolution_metadata(&mut value.current);
    for issue in &mut value.retained {
        issue.issue.full_path = None;
    }
    value
}
