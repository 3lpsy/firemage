use super::super::store::merge;
use super::super::tests::{issue, snapshot};
use firemage_mount_types::*;

fn proof(value: &MountDiagnostics, mask: u32, all_clear: bool) -> MountIssueResolution {
    MountIssueResolution {
        watch_id: MountIssueWatch::from_retained(&value.retained).digest(),
        resolved_mask: mask,
        all_clear,
    }
}

#[test]
fn exact_proof_resolves_truncated_history_but_incomplete_or_mismatched_proof_cannot() {
    let mut value = MountDiagnostics::default();
    merge(&mut value, &snapshot(1, vec![issue()], false));
    let mut current = snapshot(2, vec![], true);
    current.issues_truncated = true;
    current.issue_resolution = Some(proof(&value, 0, false));
    merge(&mut value, &current);
    assert_eq!(value.retained[0].resolved_at_ms, None);
    current.observed_at_ms = 3;
    current.issue_resolution.as_mut().unwrap().resolved_mask = 1;
    current.scan_complete = false;
    merge(&mut value, &current);
    assert_eq!(value.retained[0].resolved_at_ms, None);
    current.observed_at_ms = 4;
    current.scan_complete = true;
    current.issues_truncated = false;
    current.issue_resolution.as_mut().unwrap().watch_id = MountIssueWatch::default().digest();
    merge(&mut value, &current);
    assert_eq!(
        value.retained[0].resolved_at_ms, None,
        "new proof must not fall back to a short sample"
    );
    current.observed_at_ms = 5;
    current.issues_truncated = true;
    current.issue_resolution = Some(proof(&value, 1, false));
    assert!(!super::super::history::is_unchanged(
        &current,
        &value.current
    ));
    merge(&mut value, &current);
    assert_eq!(value.retained[0].resolved_at_ms, Some(5));
}

#[test]
fn message_updates_reuse_identity_and_restart_reseeds_only_unacknowledged_watches() {
    let mut value = MountDiagnostics::default();
    merge(&mut value, &snapshot(1, vec![issue()], false));
    let mut updated = issue();
    updated.message = "Retrying the changed file.".into();
    updated.full_path = Some(RelativePath::new(b"busy/file").unwrap());
    merge(&mut value, &snapshot(2, vec![updated.clone()], false));
    assert_eq!(value.retained.len(), 1);
    assert_eq!(value.retained[0].first_seen_ms, 1);
    assert_eq!(value.retained[0].issue, updated);
    let watch =
        super::super::watch::pending(&value, Some(&MountDiagnosticSnapshot::default())).unwrap();
    let acknowledged = MountDiagnosticSnapshot {
        watched_issue_set: Some(watch.digest()),
        ..Default::default()
    };
    assert!(super::super::watch::pending(&value, Some(&acknowledged)).is_none());
    assert!(
        super::super::watch::pending(&value, Some(&MountDiagnosticSnapshot::default())).is_some()
    );
}

#[test]
fn ambiguous_legacy_paths_require_globally_clear_complete_evidence() {
    let mut value = MountDiagnostics::default();
    let mut legacy = issue();
    legacy.path = format!("{}...", "x".repeat(253));
    merge(&mut value, &snapshot(1, vec![legacy], false));
    assert!(
        MountIssueWatch::from_retained(&value.retained)
            .issues
            .is_empty()
    );
    let mut current = snapshot(2, vec![], true);
    current.issue_resolution = Some(proof(&value, 0, false));
    merge(&mut value, &current);
    assert_eq!(value.retained[0].resolved_at_ms, None);
    current.observed_at_ms = 3;
    current.scan_complete = false;
    current.issue_resolution.as_mut().unwrap().all_clear = true;
    merge(&mut value, &current);
    assert_eq!(value.retained[0].resolved_at_ms, None);
    current.observed_at_ms = 4;
    current.scan_complete = true;
    merge(&mut value, &current);
    assert_eq!(value.retained[0].resolved_at_ms, Some(4));
}

#[test]
fn long_path_history_remains_within_the_existing_persisted_byte_limit() {
    let mut value = MountDiagnostics {
        mount_id: "mount".into(),
        ..Default::default()
    };
    let prefix = (0..15)
        .map(|_| "x".repeat(255))
        .collect::<Vec<_>>()
        .join("/");
    for index in 0..32 {
        let path = RelativePath::new(format!("{prefix}/{index}").as_bytes()).unwrap();
        let issue = MountFileIssue {
            side: IssueSide::Source,
            path: MountFileIssue::display_path(&path),
            full_path: Some(path),
            code: ScanIssueCode::Changed,
            message: "changed".into(),
        };
        merge(&mut value, &snapshot(index + 1, vec![issue], false));
        assert!(serde_json::to_vec(&value).unwrap().len() <= 64 * 1024);
    }
    assert!(value.retained_truncated);
    assert!(value.retained.len() < 32);
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("diagnostic.json");
    std::fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
    assert_eq!(super::super::store::read(&path, "mount").unwrap(), value);
    MountIssueWatch::from_retained(&value.retained)
        .ensure_valid()
        .unwrap();
}
