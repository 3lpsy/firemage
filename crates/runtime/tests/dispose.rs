use firemage_runtime::Runtime;

/// Host cleanup must tolerate ids that never ran and repeated calls; a dead socket file in
/// `sockets/` is not an orphan.
#[tokio::test]
async fn dispose_is_idempotent_and_ignores_dead_sockets() {
    let directory = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let user = firemage_queries::add_user(&db, "operator".into(), None, true, None)
        .await
        .unwrap();
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            ..Default::default()
        },
    );
    assert!(
        runtime
            .dispose_host_state("01234567-89ab-cdef-0123-456789abcdef")
            .await
            .is_empty()
    );
    let vm = runtime
        .define(
            &user.id,
            serde_json::from_value(serde_json::json!({"name":"vm"})).unwrap(),
        )
        .await
        .unwrap();
    assert!(runtime.dispose_host_state(&vm.id).await.is_empty());
    assert!(runtime.dispose_host_state(&vm.id).await.is_empty());
    let sockets = directory.path().join("sockets");
    std::fs::create_dir_all(&sockets).unwrap();
    let dead = sockets.join("dead.sock");
    drop(std::os::unix::net::UnixListener::bind(&dead).unwrap());
    assert!(runtime.stop_orphans().await.is_empty());
    assert!(dead.exists(), "dispose never removes files itself");
}
