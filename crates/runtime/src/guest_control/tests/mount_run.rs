use super::*;
use firemage_guest_control_protocol::{Binding, MountRunBinding, Status};
use firemage_mount_types::{
    AttachmentDefinition, GuestAttachmentConfig, MountRunPhase, MountStartup,
};

#[tokio::test]
async fn cold_boot_retires_previous_freeze_without_changing_snapshot_adoption() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap();
    let definition = serde_json::from_value(serde_json::json!({
        "name":"workspace", "source":{"kind":"remote","endpoint_id":"directory"}
    }))
    .unwrap();
    let mount = firemage_queries::insert_mount(&db, &owner.id, &definition, "directory")
        .await
        .unwrap();
    let spec: VmSpec = serde_json::from_value(serde_json::json!({
        "name":"cold-boot", "mount_init":"managed-v1",
        "mounts":[{"mount_id":mount.id, "guest_path":"/workspace"}]
    }))
    .unwrap();
    let row = firemage_queries::insert_vm(
        &db,
        &owner.id,
        &spec.name,
        serde_json::to_string(&spec).unwrap(),
        directory.path().join("vm.sock").to_str().unwrap().into(),
    )
    .await
    .unwrap();
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            ..Default::default()
        },
    );
    runtime.record_guest_boot(&row, &spec).await.unwrap();
    let snapshot = runtime.guest_boot_snapshot(&row.id).unwrap().unwrap();
    runtime.record_mounts_frozen(&row.id, &spec).unwrap();
    runtime
        .restore_guest_boot_snapshot(&row.id, &snapshot)
        .unwrap();
    runtime.adopt_restored_guest_boot(&row).await.unwrap();
    assert!(runtime.is_mount_restore_pending(&row.id, &spec).unwrap());

    runtime.record_guest_boot(&row, &spec).await.unwrap();
    assert!(!runtime.is_mount_restore_pending(&row.id, &spec).unwrap());
    let mut changed = spec.clone();
    changed.mounts[0].guest_path = "/new-workspace".into();
    assert!(!runtime.is_mount_restore_pending(&row.id, &changed).unwrap());
}

#[tokio::test]
async fn saved_mount_identity_preserves_boot_choices_and_tracks_live_generations() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap();
    let spec: VmSpec = serde_json::from_value(serde_json::json!({"name":"identity","guest_agent":true,"rootfs":{"kind":"oci","image":"example/guest:1","size_mib":128}})).unwrap();
    let row = firemage_queries::insert_vm(
        &db,
        &owner.id,
        "identity",
        serde_json::to_string(&spec).unwrap(),
        "/unused.sock".into(),
    )
    .await
    .unwrap();
    let pid = std::process::id() as i32;
    firemage_queries::set_process(
        &db,
        &row.id,
        pid,
        firemage_runtime_process::identity(pid).unwrap(),
    )
    .await
    .unwrap();
    let row = firemage_queries::vm(&db, &owner.id, &row.id).await.unwrap();
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            ..Default::default()
        },
    );
    runtime.record_guest_boot(&row, &spec).await.unwrap();
    assert!(runtime.guest_mount_run_identity(&row).unwrap().is_none());
    let binding = Binding {
        generation: 1,
        config: GuestAttachmentConfig {
            include: firemage_mount_types::default_include_patterns(),
            attachment: AttachmentDefinition {
                mount_id: "project".into(),
                guest_path: "/workspace".into(),
                startup: MountStartup::Blocking,
                direction: Default::default(),
                read_only: false,
                permissions: Default::default(),
            },
            limits: Default::default(),
            ignore: vec![],
        },
    };
    let mut status = Status {
        mounts: vec![binding.clone()],
        ..Default::default()
    };
    let original = runtime.prepare_guest_mount_run(&row, &status).unwrap();
    assert_eq!(
        original.boot_bindings,
        vec![MountRunBinding::from(&binding)]
    );
    status.mounts[0].generation = 2;
    runtime.record_guest_control_status(&row, &status).unwrap();
    let current = runtime.guest_mount_run_identity(&row).unwrap().unwrap();
    assert_eq!(current.run_token, original.run_token);
    assert_eq!(current.boot_bindings, original.boot_bindings);
    assert_eq!(current.current_bindings[0].generation, 2);
    let owner = uuid::Uuid::new_v4().to_string();
    runtime
        .record_guest_mount_phase(&row, MountRunPhase::Suspended, Some(owner.clone()))
        .unwrap();
    assert_eq!(runtime.guest_mount_freeze_owner(&row).unwrap(), Some(owner));
    let saved = runtime.guest_boot_snapshot(&row.id).unwrap().unwrap();
    runtime
        .restore_guest_boot_snapshot(&row.id, &saved)
        .unwrap();
    runtime.adopt_restored_guest_boot(&row).await.unwrap();
    let restored = runtime.guest_mount_run_identity(&row).unwrap().unwrap();
    assert_ne!(restored.run_token, original.run_token);
    assert_eq!(restored.phase, MountRunPhase::Suspended);
    assert_eq!(restored.boot_bindings[0].generation, 2);
    let mut changed = row.clone();
    changed.process_start = Some("different-process".into());
    assert!(
        runtime
            .guest_mount_run_identity(&changed)
            .unwrap()
            .is_none()
    );
    let mut malformed = saved;
    malformed["mount_run"]["control_version"] = serde_json::json!(1);
    assert!(
        runtime
            .restore_guest_boot_snapshot(&row.id, &malformed)
            .is_err()
    );
}
