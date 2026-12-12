use super::store::merge;
use firemage_mount_types::*;
pub(super) fn snapshot(
    at: u64,
    issues: Vec<MountFileIssue>,
    complete: bool,
) -> MountDiagnosticSnapshot {
    MountDiagnosticSnapshot {
        observed_at_ms: at,
        issues,
        scan_complete: complete,
        ..Default::default()
    }
}
pub(super) fn issue() -> MountFileIssue {
    MountFileIssue {
        side: IssueSide::Source,
        path: "busy/file".into(),
        full_path: None,
        code: ScanIssueCode::Changed,
        message: "File changed while reading".into(),
    }
}
#[test]
fn interrupted_or_truncated_pass_does_not_resolve_retained_issues() {
    let mut value = MountDiagnostics::default();
    merge(&mut value, &snapshot(1, vec![issue()], true));
    merge(&mut value, &snapshot(2, vec![], false));
    assert_eq!(value.retained[0].resolved_at_ms, None);
    let mut truncated = snapshot(3, vec![], true);
    truncated.issues_truncated = true;
    merge(&mut value, &truncated);
    assert_eq!(value.retained[0].resolved_at_ms, None);
    merge(&mut value, &snapshot(4, vec![], true));
    assert_eq!(value.retained[0].resolved_at_ms, Some(4));
    merge(&mut value, &snapshot(5, vec![issue()], true));
    assert_eq!(value.retained[0].first_seen_ms, 1);
    assert_eq!(value.retained[0].last_seen_ms, 5);
    assert_eq!(value.retained[0].resolved_at_ms, None);
}
#[test]
fn worker_restart_preserves_last_failure_until_same_attachment_completes() {
    let mut value = MountDiagnostics::default();
    let mut failed = snapshot(1, vec![], false);
    failed.error = Some("Source read timed out".into());
    merge(&mut value, &failed);
    merge(&mut value, &snapshot(2, vec![], false));
    assert_eq!(value.current.error, failed.error);
    merge(&mut value, &snapshot(3, vec![], true));
    assert_eq!(value.current.error, None);
}

#[tokio::test]
async fn retained_diagnostics_require_vm_ownership_and_current_mount_grant() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "owner".into(), None, false, None)
        .await
        .unwrap()
        .id;
    let reader = firemage_queries::add_user(&db, "reader".into(), None, false, None)
        .await
        .unwrap()
        .id;
    let runtime = crate::Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            mount_policy: Some(firemage_config::MountHostPolicy {
                allow_remote: true,
                worker_uid: Some(65534),
                worker_gid: Some(65534),
                ..Default::default()
            }),
            ..Default::default()
        },
    );
    let mount = runtime
        .create_mount(
            &owner,
            serde_json::from_value(serde_json::json!({
                "name": "shared", "source": { "kind": "remote", "endpoint_id": "disconnected" }
            }))
            .unwrap(),
        )
        .await
        .unwrap();
    firemage_queries::set_mount_grant(
        &runtime.db,
        &owner,
        &mount.id,
        &firemage_wire::MountGrant {
            user_id: reader.clone(),
            write: false,
        },
    )
    .await
    .unwrap();
    let vm = firemage_queries::insert_vm(&runtime.db, &reader, "progress", serde_json::json!({
        "name": "progress", "mount_init": "managed-v1", "mounts": [{"mount_id": mount.id, "guest_path": "/workspace", "direction": "host-to-vm"}]
    }).to_string(), directory.path().join("absent.sock").to_str().unwrap().into()).await.unwrap();
    runtime
        .record_mount_diagnostics(
            &mount.id,
            &firemage_mount_worker::WorkerStatus {
                active_attachment: Some(vm.id.clone()),
                activity: None,
                diagnostics: [(
                    vm.id.clone(),
                    MountDiagnosticSnapshot {
                        observed_at_ms: 1,
                        issues: vec![MountFileIssue {
                            full_path: Some(RelativePath::new(b"busy/file").unwrap()),
                            ..issue()
                        }],
                        watched_issue_set: Some(MountIssueWatch::default().digest()),
                        issue_resolution: Some(MountIssueResolution {
                            watch_id: MountIssueWatch::default().digest(),
                            resolved_mask: 0,
                            all_clear: false,
                        }),
                        activity: Some(SyncActivity {
                            phase: SyncPhase::Staging,
                            bytes_staged: 4096,
                            ..Default::default()
                        }),
                        ..Default::default()
                    },
                )]
                .into_iter()
                .collect(),
                revision: 0,
                attachments: 1,
                source_connected: true,
                source_failed: false,
                source_epoch: 0,
                failed_attachments: vec![],
                attachment_states: Default::default(),
                attachment_errors: Default::default(),
                error: None,
            },
        )
        .await
        .unwrap();
    let presented = runtime
        .vm_mount_diagnostics(&reader, &vm.id, &mount.id)
        .await
        .unwrap();
    let bytes = serde_json::to_string(&presented).unwrap();
    assert!(!bytes.contains("full_path"));
    assert!(!bytes.contains("watched_issue_set"));
    assert!(!bytes.contains("issue_resolution"));
    assert_eq!(presented.current.issues, vec![issue()]);
    assert_eq!(presented.retained.len(), 1);
    let stored = super::store::read(
        &directory
            .path()
            .join("mount-diagnostics")
            .join(&mount.id)
            .join(format!("{}.json", vm.id)),
        &mount.id,
    )
    .unwrap();
    assert!(stored.current.issues[0].full_path.is_some());
    assert!(stored.retained[0].issue.full_path.is_some());
    assert!(stored.current.watched_issue_set.is_some());
    assert!(stored.current.issue_resolution.is_some());
    runtime
        .record_mount_failure(
            &mount.id,
            &vm.id,
            &firemage_mount_worker::WorkerFailure {
                kind: firemage_mount_worker::FailureKind::Retryable,
                reconnect: true,
                message: "Source read timed out".into(),
            },
        )
        .await
        .unwrap();
    let value = runtime
        .vm_mount_diagnostics(&reader, &vm.id, &mount.id)
        .await
        .unwrap();
    assert_eq!(
        value.current.error.as_deref(),
        Some("Source read timed out")
    );
    assert_eq!(
        value.current.activity.as_ref().unwrap().phase,
        SyncPhase::Staging
    );
    assert_eq!(value.current.activity.as_ref().unwrap().bytes_staged, 4096);
    let persisted = super::store::read(
        &directory
            .path()
            .join("mount-diagnostics")
            .join(&mount.id)
            .join(format!("{}.json", vm.id)),
        &mount.id,
    )
    .unwrap();
    assert_eq!(persisted.current, value.current);
    assert!(
        runtime
            .vm_mount_diagnostics(&owner, &vm.id, &mount.id)
            .await
            .is_err()
    );
    firemage_queries::revoke_mount_grant(&runtime.db, &owner, &mount.id, &reader)
        .await
        .unwrap();
    assert!(
        runtime
            .vm_mount_diagnostics(&reader, &vm.id, &mount.id)
            .await
            .is_err()
    );
}

#[test]
fn stale_success_cannot_erase_a_newer_binding_failure_or_resolve_its_issues() {
    let mut value = MountDiagnostics::default();
    let mut failed = snapshot(20, vec![issue()], false);
    failed.error = Some("Binding connection was lost".into());
    merge(&mut value, &failed);
    merge(&mut value, &snapshot(19, vec![], true));
    assert_eq!(value.current.error, failed.error);
    assert_eq!(value.retained[0].resolved_at_ms, None);
    assert_eq!(value.current.observed_at_ms, 20);
}

mod resolution;
