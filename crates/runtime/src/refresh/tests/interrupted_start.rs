use crate::Runtime;
use firemage_guest_control_protocol::Status;
use firemage_mount_types::MountRunPhase;
use serde_json::json;

#[tokio::test]
async fn interrupted_running_start_is_stopped_and_job_finalized() {
    for phase in [
        None,
        Some(MountRunPhase::Preparing),
        Some(MountRunPhase::Active),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
        let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
            .await
            .unwrap();
        let socket = directory.path().join("vmm.sock");
        let spec: firemage_wire::VmSpec = serde_json::from_value(json!({
            "name":"interrupted", "kind":"job", "mount_init":"managed-v1",
            "security":{"mode":"trusted"}
        }))
        .unwrap();
        let row = firemage_queries::insert_vm(
            &db,
            &owner.id,
            &spec.name,
            serde_json::to_string(&spec).unwrap(),
            socket.to_str().unwrap().into(),
        )
        .await
        .unwrap();
        let mut child = crate::vmm_fixture::spawn(&socket, &directory.path().join("unused")).await;
        let pid = child.id().unwrap() as i32;
        firemage_queries::set_process(
            &db,
            &row.id,
            pid,
            firemage_runtime_process::identity(pid).unwrap(),
        )
        .await
        .unwrap();
        let row = firemage_queries::vm(&db, &owner.id, &row.id).await.unwrap();
        let row = firemage_queries::set_vm_state(&db, row, "starting", None, Some(pid))
            .await
            .unwrap();
        let run = firemage_queries::insert_run(&db, &owner.id, &row.id, None)
            .await
            .unwrap();
        let config = firemage_config::Server {
            data_dir: Some(directory.path().into()),
            allow_trusted_vms: Some(true),
            ..Default::default()
        };
        let original = Runtime::new(db.clone(), config.clone());
        original.record_guest_boot(&row, &spec).await.unwrap();
        if let Some(phase) = phase {
            original
                .prepare_guest_mount_run(&row, &Status::default())
                .unwrap();
            original
                .record_guest_mount_phase(&row, phase, None)
                .unwrap();
        }
        drop(original);
        let restarted = Runtime::new(db.clone(), config);
        let observed = restarted.refresh(row.clone()).await.unwrap();
        assert_eq!(observed.state, "failed", "phase {phase:?}");
        assert!(observed.error.unwrap().contains("start did not complete"));
        assert!(observed.pid.is_none());
        assert!(!firemage_runtime_process::is_alive(
            pid,
            row.process_start.as_deref().unwrap()
        ));
        child.wait().await.unwrap();
        let run = firemage_queries::run(&db, &owner.id, &row.id, &run.id)
            .await
            .unwrap();
        assert_eq!(run.state, "failed");
        assert!(run.finished_at.is_some());
        assert!(
            firemage_queries::active_run(&db, &owner.id, &row.id)
                .await
                .unwrap()
                .is_none()
        );
    }
}

#[tokio::test]
async fn interrupted_start_retains_cleanup_intent_when_process_cannot_be_stopped() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap();
    let row = firemage_queries::insert_vm(
        &db,
        &owner.id,
        "retry",
        json!({"name":"retry","security":{"mode":"trusted"}}).to_string(),
        directory
            .path()
            .join("unused.sock")
            .to_str()
            .unwrap()
            .into(),
    )
    .await
    .unwrap();
    // The process guard refuses the test executable before attempting any signal.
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
    let mut row = firemage_queries::set_vm_state(&db, row, "starting", None, Some(pid))
        .await
        .unwrap();
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            ..Default::default()
        },
    );
    for _ in 0..2 {
        row = runtime.refresh(row).await.unwrap();
        assert_eq!(row.state, "starting");
        assert_eq!(row.pid, Some(pid));
        assert!(
            row.error
                .as_deref()
                .unwrap()
                .contains("interrupted start could not be stopped")
        );
    }
}
