use super::*;

fn file_issue() -> MountFileIssue {
    MountFileIssue {
        side: firemage_mount_types::IssueSide::Guest,
        path: ".codex/state.sqlite-wal".into(),
        full_path: None,
        code: ScanIssueCode::Changed,
        message: "File changed while copying.".into(),
    }
}

#[test]
fn resolved_history_does_not_keep_the_issues_section_or_indicator_visible() {
    let mut value = MountDiagnostics {
        retained_truncated: true,
        retained: vec![firemage_mount_types::RetainedMountIssue {
            issue: file_issue(),
            first_seen_ms: 1,
            last_seen_ms: 2,
            resolved_at_ms: Some(3),
        }],
        ..Default::default()
    };
    assert!(active_file_issues(&value).is_empty());
    assert!(!is_issue_active(Some(&value)));

    value.current.issues.push(file_issue());
    value.current.observed_at_ms = 4;
    assert_eq!(active_file_issues(&value), vec![(&file_issue(), 4)]);
    assert!(is_issue_active(Some(&value)));

    value.retained[0].resolved_at_ms = None;
    assert_eq!(active_file_issues(&value).len(), 1);
}

#[test]
fn an_error_or_truncated_current_sample_still_counts_as_an_active_issue() {
    let mut value = MountDiagnostics::default();
    value.current.error = Some("Source disconnected".into());
    assert!(is_issue_active(Some(&value)));
    value.current.error = None;
    value.current.issues_truncated = true;
    assert!(is_issue_active(Some(&value)));
    value.current.issues_truncated = false;
    assert!(!is_issue_active(Some(&value)));
}

#[test]
fn staging_progress_includes_reused_bytes_and_reserves_completion_for_commit() {
    let mut activity = SyncActivity {
        phase: SyncPhase::Staging,
        operations_total: Some(4),
        ..Default::default()
    };
    activity.metrics.staging_bytes_total = 100;
    activity.metrics.staging_bytes_ready = 60;
    assert_eq!(progress_label("Syncing", Some(&activity)), "Syncing (30%)");
    activity.metrics.staging_bytes_ready = 100;
    assert_eq!(progress_label("Syncing", Some(&activity)), "Syncing (50%)");
    activity.phase = SyncPhase::Applying;
    activity.operations_completed = 2;
    assert_eq!(progress_label("Syncing", Some(&activity)), "Syncing (75%)");
    activity.operations_completed = 4;
    activity.phase = SyncPhase::Committing;
    assert_eq!(progress_label("Syncing", Some(&activity)), "Syncing (99%)");
    activity.phase = SyncPhase::Complete;
    assert_eq!(progress_label("Syncing", Some(&activity)), "Syncing (100%)");
    assert_eq!(progress_label("Ready", Some(&activity)), "Ready");
}

#[test]
fn interleaved_staging_and_applying_credit_only_completed_work() {
    let mut activity = SyncActivity {
        phase: SyncPhase::Applying,
        operations_total: Some(4),
        operations_completed: 1,
        ..Default::default()
    };
    activity.metrics.staging_bytes_total = 100;
    activity.metrics.staging_bytes_ready = 25;
    assert_eq!(progress_label("Syncing", Some(&activity)), "Syncing (24%)");
    activity.phase = SyncPhase::Staging;
    assert_eq!(progress_label("Syncing", Some(&activity)), "Syncing (24%)");
    activity.metrics.staging_bytes_ready = 50;
    assert_eq!(progress_label("Syncing", Some(&activity)), "Syncing (37%)");
    activity.phase = SyncPhase::Applying;
    activity.operations_completed = 2;
    assert_eq!(progress_label("Syncing", Some(&activity)), "Syncing (50%)");
}
