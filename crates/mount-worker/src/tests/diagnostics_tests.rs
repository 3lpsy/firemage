use crate::{AttachmentState, WorkerStatus, control::Reply, diagnostics::bounded_snapshot};
use firemage_mount_types::{
    IssueSide, MountDiagnosticSnapshot, MountFileIssue, ScanIssueCode, SyncActivity,
};

#[test]
fn shared_worker_diagnostics_fit_control_reply_with_escaped_paths_and_errors() {
    let issue = MountFileIssue {
        side: IssueSide::Guest,
        path: "\\\"".repeat(128),
        full_path: None,
        code: ScanIssueCode::PermissionDenied,
        message: "\\\"".repeat(128),
    };
    let snapshot = MountDiagnosticSnapshot {
        observed_at_ms: u64::MAX,
        activity: Some(SyncActivity::default()),
        error: Some("\\\"".repeat(256)),
        issues: vec![issue; 4],
        scan_complete: false,
        issues_truncated: false,
        issue_resolution: Some(firemage_mount_types::MountIssueResolution {
            watch_id: firemage_mount_types::MountIssueWatch::default().digest(),
            resolved_mask: 0,
            all_clear: false,
        }),
        ..Default::default()
    };
    let ids: Vec<_> = (0..64).map(|_| uuid::Uuid::new_v4().to_string()).collect();
    let diagnostics = ids
        .iter()
        .map(|id| {
            let bounded = bounded_snapshot(snapshot.clone(), ids.len());
            bounded.ensure_valid().unwrap();
            assert!(bounded.issues_truncated);
            (id.clone(), bounded)
        })
        .collect();
    let status = WorkerStatus {
        active_attachment: Some(ids[0].clone()),
        activity: Some(SyncActivity::default()),
        diagnostics,
        revision: u64::MAX,
        attachments: ids.len(),
        source_connected: true,
        source_failed: false,
        source_epoch: u64::MAX,
        failed_attachments: ids.clone(),
        attachment_states: ids
            .iter()
            .map(|id| (id.clone(), AttachmentState::Failed))
            .collect(),
        attachment_errors: ids
            .iter()
            .map(|id| (id.clone(), "\\\"".repeat(256)))
            .collect(),
        error: Some("\\\"".repeat(256)),
    };
    let actor = crate::actor_state::ActorControl::default();
    for id in &ids {
        crate::diagnostic_watch::register(&actor, &status, id.clone(), Default::default()).unwrap();
    }
    let status = crate::diagnostics::active_status(&status, &actor);
    assert!(status.diagnostics.values().all(
        |snapshot| snapshot.watched_issue_set.is_some() && snapshot.issue_resolution.is_some()
    ));
    assert!(
        serde_json::to_vec(&Reply::Status(Box::new(status)))
            .unwrap()
            .len()
            < 256 * 1024
    );
}
