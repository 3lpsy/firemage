use crate::Runtime;
use firemage_firecracker::Firecracker;

#[tokio::test]
async fn failed_start_cleanup_retains_process_identity_across_runtime_restart() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "operator".into(), None, true, None)
        .await
        .unwrap();
    let config = firemage_config::Server {
        data_dir: Some(directory.path().into()),
        allow_trusted_vms: Some(true),
        ..Default::default()
    };
    let runtime = Runtime::new(db.clone(), config.clone());
    let vm = runtime
        .define(
            &owner.id,
            serde_json::from_value(serde_json::json!({
                "name":"failed-start", "security":{"mode":"trusted"}
            }))
            .unwrap(),
        )
        .await
        .unwrap();
    let row = firemage_queries::vm(&db, &owner.id, &vm.id).await.unwrap();
    let row = runtime
        .set_state(row, "starting", None, None)
        .await
        .unwrap();
    // Stop refuses its own PID before signaling, leaving an observable process for this test.
    let pid = std::process::id() as i32;
    let identity = firemage_runtime_process::identity(pid).unwrap();
    firemage_queries::set_process(&db, &vm.id, pid, identity.clone())
        .await
        .unwrap();
    let fc = Firecracker::new(std::path::Path::new(&row.socket)).unwrap();
    runtime
        .record_action_failure(row, "start", None, &fc, &anyhow::anyhow!("launch failed"))
        .await
        .unwrap();
    drop(runtime);

    let restarted = Runtime::new(db.clone(), config);
    let row = firemage_queries::vm(&db, &owner.id, &vm.id).await.unwrap();
    assert_eq!(row.state, "starting");
    assert_eq!(row.pid, Some(pid));
    assert_eq!(row.process_start.as_deref(), Some(identity.as_str()));
    assert!(restarted.ensure_stopped_process(&row).await.is_err());
    let row = restarted.refresh(row).await.unwrap();
    assert_eq!(row.state, "starting");
    assert!(
        row.error
            .as_deref()
            .unwrap()
            .contains("interrupted start could not be stopped")
    );
    assert!(restarted.stop_action(&owner.id, &vm.id).await.is_err());
}

#[tokio::test]
async fn failed_start_cleanup_stops_owned_child_when_database_read_fails() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "operator".into(), None, true, None)
        .await
        .unwrap();
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            allow_trusted_vms: Some(true),
            ..Default::default()
        },
    );
    let vm = runtime
        .define(
            &owner.id,
            serde_json::from_value(serde_json::json!({
                "name":"database-failure", "security":{"mode":"trusted"}
            }))
            .unwrap(),
        )
        .await
        .unwrap();
    let row = firemage_queries::vm(&runtime.db, &owner.id, &vm.id)
        .await
        .unwrap();
    let row = runtime
        .set_state(row, "starting", None, None)
        .await
        .unwrap();
    let child = tokio::process::Command::new("sleep")
        .arg("60")
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let pid = child.id().unwrap() as i32;
    let identity = firemage_runtime_process::identity(pid).unwrap();
    runtime.children.lock().await.insert(vm.id.clone(), child);
    // A spawn can succeed before its identity is persisted; cleanup must still reach the child.
    runtime.db.clone().close().await.unwrap();
    assert!(
        firemage_queries::vm(&runtime.db, &owner.id, &vm.id)
            .await
            .is_err()
    );
    let fc = Firecracker::new(std::path::Path::new(&row.socket)).unwrap();
    assert!(
        runtime
            .record_action_failure(row, "start", None, &fc, &anyhow::anyhow!("launch failed"))
            .await
            .is_err(),
        "failed-state persistence should still report the database outage"
    );
    assert!(!runtime.children.lock().await.contains_key(&vm.id));
    assert!(!firemage_runtime_process::is_alive(pid, &identity));
}

#[tokio::test]
async fn late_start_cleanup_is_durable_before_first_cleanup_wait() {
    use std::time::Duration;
    let directory = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("state.db").display()
    );
    let db = firemage_queries::connect(&url).await.unwrap();
    let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap();
    let mount = firemage_queries::insert_mount(&db, &owner.id, &serde_json::from_value(
        serde_json::json!({"name":"workspace", "source":{"kind":"remote","endpoint_id":"fixture"}}),
    ).unwrap(), "fixture").await.unwrap();
    let socket = directory.path().join("vmm.sock");
    let spec = serde_json::json!({
        "name":"late-job", "kind":"job", "security":{"mode":"trusted"},
        "mount_init":"managed-v1", "mounts":[{"mount_id":mount.id,"guest_path":"/workspace"}]
    });
    let row = firemage_queries::insert_vm(
        &db,
        &owner.id,
        "late-job",
        spec.to_string(),
        socket.to_str().unwrap().into(),
    )
    .await
    .unwrap();
    let mut child = crate::vmm_fixture::spawn(&socket, &directory.path().join("unused")).await;
    let pid = child.id().unwrap() as i32;
    let identity = firemage_runtime_process::identity(pid).unwrap();
    firemage_queries::set_process(&db, &row.id, pid, identity.clone())
        .await
        .unwrap();
    let row = firemage_queries::vm(&db, &owner.id, &row.id).await.unwrap();
    let run = firemage_queries::insert_run(&db, &owner.id, &row.id, None)
        .await
        .unwrap();
    let config = firemage_config::Server {
        data_dir: Some(directory.path().into()),
        allow_trusted_vms: Some(true),
        ..Default::default()
    };
    let runtime = Runtime::new(db.clone(), config.clone());
    let running = runtime
        .set_state(row, "running", None, Some(pid))
        .await
        .unwrap();
    let mut rollback = running.clone();
    rollback.state = "starting".into();
    let gate = runtime.lock(&format!("mount-config:{}", mount.id)).await;
    let fc = Firecracker::new(&socket).unwrap();
    let error = anyhow::anyhow!("late service failure");
    let mut failure = Box::pin(runtime.record_action_failure(rollback, "start", None, &fc, &error));
    // Reaping takes this held lock before process termination. Drop the operation at that await.
    assert!(
        tokio::time::timeout(Duration::from_millis(500), &mut failure)
            .await
            .is_err()
    );
    drop(failure);
    assert!(firemage_runtime_process::is_alive(pid, &identity));
    drop(gate);
    drop(runtime);
    db.close().await.unwrap();

    let db = firemage_queries::connect(&url).await.unwrap();
    let restarted = Runtime::new(db.clone(), config);
    let row = firemage_queries::vm(&db, &owner.id, &running.id)
        .await
        .unwrap();
    let recovered = restarted.refresh(row).await.unwrap();
    assert_eq!(
        recovered.state, "failed",
        "late rollback intent disappeared on reopen"
    );
    assert!(recovered.pid.is_none());
    assert!(!firemage_runtime_process::is_alive(pid, &identity));
    child.wait().await.unwrap();
    let run = firemage_queries::run(&db, &owner.id, &running.id, &run.id)
        .await
        .unwrap();
    assert_eq!(run.state, "failed");
    assert!(run.finished_at.is_some());
    assert!(
        firemage_queries::active_run(&db, &owner.id, &running.id)
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn failed_start_cleanup_still_kills_when_intent_storage_fails() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap();
    let runtime = Runtime::new(
        db.clone(),
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            allow_trusted_vms: Some(true),
            ..Default::default()
        },
    );
    let vm = runtime
        .define(
            &owner.id,
            serde_json::from_value(serde_json::json!({
                "name":"intent-io-failure", "security":{"mode":"trusted"}
            }))
            .unwrap(),
        )
        .await
        .unwrap();
    let row = firemage_queries::vm(&db, &owner.id, &vm.id).await.unwrap();
    let row = runtime
        .set_state(row, "starting", None, None)
        .await
        .unwrap();
    std::fs::create_dir_all(runtime.directory(&vm.id).join("start-pending.json")).unwrap();
    let child = tokio::process::Command::new("sleep")
        .arg("60")
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let pid = child.id().unwrap() as i32;
    let identity = firemage_runtime_process::identity(pid).unwrap();
    runtime.children.lock().await.insert(vm.id.clone(), child);
    firemage_queries::set_process(&db, &vm.id, pid, identity.clone())
        .await
        .unwrap();
    let fc = Firecracker::new(std::path::Path::new(&row.socket)).unwrap();
    let _ = runtime
        .record_action_failure(row, "start", None, &fc, &anyhow::anyhow!("launch failed"))
        .await;
    assert!(!runtime.children.lock().await.contains_key(&vm.id));
    assert!(!firemage_runtime_process::is_alive(pid, &identity));
    assert!(
        runtime
            .directory(&vm.id)
            .join("start-pending.json")
            .is_dir()
    );
}

#[test]
fn a_failed_start_copies_the_vmm_stderr_tail_into_the_vm_log() {
    use firemage_wire_vm_log::{VmLogLevel, VmLogSource};
    let directory = tempfile::tempdir().unwrap();
    let lines: Vec<String> = (0..20).map(|n| format!("line {n}")).collect();
    std::fs::write(
        directory.path().join("firecracker-stderr.log"),
        lines.join("\n") + "\nError: missing loader\n",
    )
    .unwrap();
    let vm = "0a1b2c3d-0000-4000-8000-000000000f1e";
    let (_guard, routed) = firemage_vm_log_layer::testing::record();
    super::log_vmm_stderr(vm, directory.path());
    let record = routed
        .records()
        .into_iter()
        .find(|(id, record)| id.as_str() == vm && record.message == "firecracker stderr")
        .unwrap()
        .1;
    assert_eq!(
        (record.source, record.level),
        (VmLogSource::Boot, VmLogLevel::Warn)
    );
    // Only the tail arrives, oldest first, ending with the cause.
    assert_eq!(record.fields["line"], "line 9");
}
