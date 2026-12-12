use crate::Runtime;
use firemage_mount_types::{AttachmentDefinition, MountDefinition, MountErrorCode};

#[tokio::test]
async fn readonly_status_rechecks_grants_and_never_waits_for_vm_or_catalog_gates() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let mut users = vec![];
    for name in ["owner", "reader", "other"] {
        users.push(
            firemage_queries::add_user(&db, name.into(), None, false, None)
                .await
                .unwrap()
                .id,
        );
    }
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
    let definition: MountDefinition = serde_json::from_value(serde_json::json!({
        "name": "shared", "source": {"kind": "remote", "endpoint_id": "disconnected"}
    }))
    .unwrap();
    let mount = runtime.create_mount(&users[0], definition).await.unwrap();
    firemage_queries::set_mount_grant(
        &runtime.db,
        &users[0],
        &mount.id,
        &firemage_wire::MountGrant {
            user_id: users[1].clone(),
            write: false,
        },
    )
    .await
    .unwrap();
    let attachment: AttachmentDefinition = serde_json::from_value(serde_json::json!({
        "mount_id": mount.id, "guest_path": "/workspace", "direction": "host-to-vm"
    }))
    .unwrap();
    let row = firemage_queries::insert_vm(
        &runtime.db,
        &users[1],
        "progress",
        serde_json::json!({
            "name": "progress", "mount_init": "managed-v1", "mounts": [attachment]
        })
        .to_string(),
        directory
            .path()
            .join("absent.sock")
            .to_str()
            .unwrap()
            .into(),
    )
    .await
    .unwrap();
    let _vm = runtime.lock(&row.id).await;
    let _catalog = runtime.lock("mount-catalog").await;
    let status = tokio::time::timeout(
        std::time::Duration::from_millis(500),
        runtime.vm_mount_status(&users[1], &row.id),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(
        status.availability,
        firemage_mount_types::MountStatusAvailability::Stopped
    );
    assert!(runtime.vm_mount_status(&users[2], &row.id).await.is_err());
    let before = runtime
        .mount_status_authority(&users[1], std::slice::from_ref(&attachment))
        .await;
    assert!(before[0].row.is_some() && before[0].error.is_none());
    firemage_queries::revoke_mount_grant(&runtime.db, &users[0], &mount.id, &users[1])
        .await
        .unwrap();
    let after = runtime
        .mount_status_authority(&users[1], &[attachment])
        .await;
    assert!(after[0].row.is_none());
    assert_eq!(after[0].error, Some(MountErrorCode::Removed));
    assert!(before != after);
}
