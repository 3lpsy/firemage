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
