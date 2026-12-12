use crate::Runtime;
use firemage_mount_types::{
    IssueSide, MountDiagnosticSnapshot, MountFileIssue, MountIssueResolution, MountIssueWatch,
    RelativePath, ScanIssueCode,
};
use firemage_mount_worker::{AttachmentState, WorkerStatus};

#[tokio::test]
async fn shared_worker_status_requires_vm_ownership_and_a_current_mount_grant() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let mut users = Vec::new();
    for name in ["owner", "reader"] {
        users.push(
            firemage_queries::add_user(&db, name.into(), None, false, None)
                .await
                .unwrap()
                .id,
        );
    }
    let (owner, reader) = (&users[0], &users[1]);
    let runtime = Runtime::new(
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
            owner,
            serde_json::from_value(serde_json::json!({
                "name": "shared", "source": {"kind": "remote", "endpoint_id": "disconnected"}
            }))
            .unwrap(),
        )
        .await
        .unwrap();
    firemage_queries::set_mount_grant(
        &runtime.db,
        owner,
        &mount.id,
        &firemage_wire::MountGrant {
            user_id: reader.clone(),
            write: false,
        },
    )
    .await
    .unwrap();
    let mut vms = Vec::new();
    for user in &users {
        vms.push(
            firemage_queries::insert_vm(
                &runtime.db,
                user,
                "guest",
                serde_json::json!({
                    "name": "guest", "mount_init": "managed-v1", "mounts": [{
                        "mount_id": mount.id, "guest_path": "/workspace", "direction": "host-to-vm"
                    }]
                })
                .to_string(),
                directory
                    .path()
                    .join(format!("{user}.sock"))
                    .to_str()
                    .unwrap()
                    .into(),
            )
            .await
            .unwrap(),
        );
    }
    let status = WorkerStatus {
        active_attachment: Some(vms[0].id.clone()),
        activity: Some(Default::default()),
        diagnostics: vms
            .iter()
            .map(|vm| {
                (
                    vm.id.clone(),
                    MountDiagnosticSnapshot {
                        observed_at_ms: 1,
                        issues: vec![MountFileIssue {
                            full_path: Some(
                                RelativePath::new(
                                    format!("{}/private-file", vm.owner_id).as_bytes(),
                                )
                                .unwrap(),
                            ),
                            side: IssueSide::Guest,
                            path: format!("{}/private-file", vm.owner_id),
                            code: ScanIssueCode::PermissionDenied,
                            message: "Permission denied".into(),
                        }],
                        watched_issue_set: Some(MountIssueWatch::default().digest()),
                        issue_resolution: Some(MountIssueResolution {
                            watch_id: MountIssueWatch::default().digest(),
                            resolved_mask: 0,
                            all_clear: false,
                        }),
                        ..Default::default()
                    },
                )
            })
            .collect(),
        revision: 42,
        attachments: 2,
        source_connected: true,
        source_failed: false,
        source_epoch: 7,
        failed_attachments: vms.iter().map(|vm| vm.id.clone()).collect(),
        attachment_states: vms
            .iter()
            .map(|vm| (vm.id.clone(), AttachmentState::Failed))
            .collect(),
        attachment_errors: vms
            .iter()
            .map(|vm| (vm.id.clone(), format!("{} private failure", vm.owner_id)))
            .collect(),
        error: Some(format!("{owner} private failure")),
    };
    for (index, user) in users.iter().enumerate() {
        let view = runtime
            .visible_mount_worker_status(user, &mount.id, status.clone())
            .await
            .unwrap();
        assert_eq!(view.attachments, 1);
        assert_eq!(view.revision, 42);
        assert!(view.source_connected);
        assert_eq!(view.source_epoch, 7);
        assert_eq!(
            view.active_attachment,
            (index == 0).then(|| vms[0].id.clone())
        );
        assert_eq!(view.activity.is_some(), index == 0);
        assert_eq!(view.failed_attachments, [vms[index].id.clone()]);
        let bytes = serde_json::to_string(&view).unwrap();
        assert!(bytes.contains(&vms[index].id));
        assert!(!bytes.contains(&vms[1 - index].id));
        assert!(!bytes.contains(&users[1 - index]));
        assert!(!bytes.contains("full_path"));
        assert!(!bytes.contains("watched_issue_set"));
        assert!(!bytes.contains("issue_resolution"));
        assert!(
            status.diagnostics[&vms[index].id].issues[0]
                .full_path
                .is_some()
        );
    }
    let mut unscoped = status.clone();
    unscoped.active_attachment = None;
    unscoped.attachment_errors.clear();
    let view = runtime
        .visible_mount_worker_status(reader, &mount.id, unscoped)
        .await
        .unwrap();
    assert!(view.error.is_none() && view.activity.is_none());
    firemage_queries::revoke_mount_grant(&runtime.db, owner, &mount.id, reader)
        .await
        .unwrap();
    assert!(
        runtime
            .visible_mount_worker_status(reader, &mount.id, status)
            .await
            .is_err()
    );
    assert!(
        runtime
            .mount_worker_status(reader, &mount.id)
            .await
            .is_err()
    );
}
