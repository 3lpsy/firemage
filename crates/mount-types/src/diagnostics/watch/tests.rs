use super::*;
use crate::diagnostics::{MountDiagnosticSnapshot, MountFileIssue};

fn issue(path: &[u8]) -> MountFileIssue {
    let path = RelativePath::new(path).unwrap();
    MountFileIssue {
        side: IssueSide::Source,
        path: MountFileIssue::display_path(&path),
        full_path: Some(path),
        code: ScanIssueCode::Changed,
        message: "changed".into(),
    }
}

#[test]
fn identity_preserves_full_bytes_and_ignores_message_wording() {
    let first = issue(b"dir/\xff");
    let mut changed = first.clone();
    changed.message = "File changed while copying; retrying.".into();
    assert!(first.is_same_issue(&changed));
    let mut legacy = first.clone();
    legacy.full_path = None;
    assert!(first.is_same_issue(&legacy));
    let prefix = format!("{}/", "x".repeat(255));
    let left = issue(format!("{prefix}a").as_bytes());
    let right = issue(format!("{prefix}b").as_bytes());
    assert_eq!(left.path, right.path);
    assert!(!left.is_same_issue(&right));
    let mut ambiguous = left.clone();
    ambiguous.full_path = None;
    assert!(ambiguous.identity().is_none());
    assert!(!ambiguous.is_same_issue(&left));
}

#[test]
fn old_snapshot_json_and_unambiguous_legacy_paths_remain_readable() {
    let snapshot: MountDiagnosticSnapshot = serde_json::from_str(r#"{"observed_at_ms":1,"activity":null,"error":null,"issues":[{"side":"guest","path":".codex/state.sqlite-wal","code":"changed","message":"changed"}],"issues_truncated":true,"scan_complete":true}"#).unwrap();
    snapshot.ensure_valid().unwrap();
    assert_eq!(
        snapshot.issues[0].identity().unwrap().path.as_bytes(),
        b".codex/state.sqlite-wal"
    );
    assert!(snapshot.issue_resolution.is_none());
    for invalid in ["dir/...", "../escape", "dir/\\xzz", "dir/\\x41", "dir/é"] {
        assert!(legacy_path(invalid).is_none(), "{invalid}");
    }
}

#[test]
fn watches_bind_order_and_bits_and_enforce_encoded_budget() {
    let mut watch = MountIssueWatch {
        issues: vec![
            issue(b"arg0").identity().unwrap(),
            issue(b"wal").identity().unwrap(),
        ],
    };
    watch.ensure_valid().unwrap();
    let proof = MountIssueResolution {
        watch_id: watch.digest(),
        resolved_mask: 1,
        all_clear: false,
    };
    assert!(proof.is_for(&watch));
    watch.issues.reverse();
    assert!(!proof.is_for(&watch));
    watch.issues.push(watch.issues[0].clone());
    assert!(watch.ensure_valid().is_err());
    let mut retained = Vec::new();
    let prefix = (0..15)
        .map(|_| "x".repeat(255))
        .collect::<Vec<_>>()
        .join("/");
    for index in 0..32 {
        retained.push(RetainedMountIssue {
            issue: issue(format!("{prefix}/{index}").as_bytes()),
            first_seen_ms: 1,
            last_seen_ms: 1,
            resolved_at_ms: None,
        });
    }
    let bounded = MountIssueWatch::from_retained(&retained);
    bounded.ensure_valid().unwrap();
    assert!(bounded.issues.len() < 32);
    assert!(!bounded.issues.is_empty());
    let unbounded = MountIssueWatch {
        issues: retained
            .iter()
            .map(|entry| entry.issue.identity().unwrap())
            .collect(),
    };
    assert!(unbounded.ensure_valid().is_err());
}
