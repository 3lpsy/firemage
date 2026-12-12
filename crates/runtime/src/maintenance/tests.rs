use crate::Runtime;
use firemage_wire::{VmAction, VmMaintenanceKind, VmMaintenancePhase};

async fn fixture() -> (tempfile::TempDir, Runtime, String, String) {
    let dir = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "maintainer".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(dir.path().into()),
            ..Default::default()
        },
    );
    let vm = runtime
        .define(
            &owner,
            serde_json::from_value(serde_json::json!({"name":"maintained"})).unwrap(),
        )
        .await
        .unwrap();
    (dir, runtime, owner, vm.id)
}

#[tokio::test]
async fn maintenance_is_durable_exclusive_and_never_replayed_after_restart() {
    let (_dir, runtime, owner, id) = fixture().await;
    let mut operation = runtime
        .begin_maintenance(&id, VmMaintenanceKind::Rebuild)
        .unwrap();
    assert!(
        runtime
            .begin_maintenance(&id, VmMaintenanceKind::Restart)
            .is_err()
    );
    let row = firemage_queries::vm(&runtime.db, &owner, &id)
        .await
        .unwrap();
    assert_eq!(
        runtime
            .view_current(row.clone())
            .unwrap()
            .maintenance_operation
            .unwrap()
            .phase,
        VmMaintenancePhase::Preparing
    );
    assert!(
        runtime
            .action(&owner, &id, VmAction::start())
            .await
            .unwrap_err()
            .to_string()
            .contains("maintenance")
    );
    let restarted = Runtime::new(runtime.db.clone(), runtime.config.clone());
    assert_eq!(
        restarted
            .view_current(row.clone())
            .unwrap()
            .maintenance_operation
            .unwrap()
            .phase,
        VmMaintenancePhase::Interrupted
    );
    operation.finish(&Ok(())).unwrap();
    drop(operation);
    assert_eq!(
        restarted
            .view_current(row)
            .unwrap()
            .maintenance_operation
            .unwrap()
            .phase,
        VmMaintenancePhase::Complete
    );
}

#[tokio::test]
async fn stop_cancels_pending_starts_and_errors_are_redacted() {
    let (_dir, runtime, _owner, id) = fixture().await;
    let mut operation = runtime
        .begin_maintenance(&id, VmMaintenanceKind::Restart)
        .unwrap();
    runtime.cancel_maintenance(&id);
    assert!(operation.phase(VmMaintenancePhase::Starting).is_err());
    assert!(
        runtime
            .ensure_maintenance_available(&id, Some(&operation.operation.id))
            .is_err()
    );
    operation
        .finish::<()>(&Err(anyhow::anyhow!(
            "https://name:private-password@example.com/image"
        )))
        .unwrap();
    let status = runtime.maintenance_operation(&id).unwrap().unwrap();
    assert_eq!(status.phase, VmMaintenancePhase::Failed);
    assert!(!status.error.unwrap().contains("private-password"));
}
