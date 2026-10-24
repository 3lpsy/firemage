use super::*;

#[tokio::test]
async fn detached_mutation_keeps_admission_after_request_cancellation() {
    let gate = OperationGate::default();
    let (started, ready) = tokio::sync::oneshot::channel();
    let (finish, done) = tokio::sync::oneshot::channel();
    let request = tokio::spawn(gate.enter().unwrap().scope(async move {
        spawn_operation(async move {
            started.send(()).unwrap();
            let _ = done.await;
        })
        .await
        .unwrap();
    }));
    ready.await.unwrap();
    request.abort();
    let _ = request.await;
    let frozen = gate.freeze();
    tokio::pin!(frozen);
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(20), &mut frozen)
            .await
            .is_err()
    );
    assert!(gate.enter().is_err());
    finish.send(()).unwrap();
    let reservation = frozen.await.unwrap();
    assert!(gate.enter().is_err());
    drop(reservation);
    assert!(gate.enter().is_ok());
}

#[tokio::test]
async fn cancelling_reservation_reopens_admission() {
    let gate = OperationGate::default();
    let active = gate.enter().unwrap();
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(20), gate.freeze())
            .await
            .is_err()
    );
    assert!(gate.enter().is_ok());
    drop(active);
    assert!(gate.freeze().await.is_ok());
}

#[tokio::test]
async fn cancelled_blocking_work_keeps_admission_until_the_worker_finishes() {
    let gate = OperationGate::default();
    let (started, ready) = tokio::sync::oneshot::channel();
    let (finish, done) = std::sync::mpsc::channel();
    let request = tokio::spawn(gate.enter().unwrap().scope(async move {
        spawn_blocking_operation(move || {
            started.send(()).unwrap();
            done.recv().unwrap();
        })
        .await
        .unwrap();
    }));
    ready.await.unwrap();
    request.abort();
    let _ = request.await;
    let frozen = gate.freeze();
    tokio::pin!(frozen);
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(20), &mut frozen)
            .await
            .is_err()
    );
    finish.send(()).unwrap();
    assert!(frozen.await.is_ok());
}

#[tokio::test]
async fn update_requires_stopped_state_and_no_live_socket_and_blocks_new_actions() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::ensure_direct_owner(&db).await.unwrap();
    let runtime = crate::Runtime::new(
        db.clone(),
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            ..Default::default()
        },
    );
    let vm = runtime
        .define(
            &owner.id,
            serde_json::from_value(serde_json::json!({"name":"updater-test"})).unwrap(),
        )
        .await
        .unwrap();
    assert!(runtime.update_vm_blockers().await.unwrap().is_empty());
    for state in ["running", "paused", "starting", "stopping", "ready"] {
        let row = firemage_queries::vm(&db, &owner.id, &vm.id).await.unwrap();
        firemage_queries::set_vm_state(&db, row, state, None, None)
            .await
            .unwrap();
        assert_eq!(runtime.update_vm_blockers().await.unwrap().len(), 1);
    }
    let row = firemage_queries::vm(&db, &owner.id, &vm.id).await.unwrap();
    let row = firemage_queries::set_vm_state(&db, row, "stopped", None, None)
        .await
        .unwrap();
    std::fs::create_dir_all(std::path::Path::new(&row.socket).parent().unwrap()).unwrap();
    let socket = tokio::net::UnixListener::bind(&row.socket).unwrap();
    assert_eq!(runtime.update_vm_blockers().await.unwrap().len(), 1);
    drop(socket);
    let _freeze = runtime.freeze_for_update().await.unwrap();
    let error = runtime
        .action(&owner.id, &vm.id, firemage_wire::VmAction::start())
        .await
        .unwrap_err();
    assert!(error.to_string().contains("server update in progress"));
}
