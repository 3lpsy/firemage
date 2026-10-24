use crate::Runtime;
use firemage_wire::{MountDefinition, MountUpdate};

#[tokio::test]
async fn source_revision_is_rechecked_after_acquiring_configuration_lock() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap();
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            ..Default::default()
        },
    );
    let definition: MountDefinition = serde_json::from_value(serde_json::json!({
        "name":"source", "source":{"kind":"remote", "endpoint_id":"directory"},
        "include": ["src/**"]
    }))
    .unwrap();
    let row = firemage_queries::insert_mount(&runtime.db, &owner.id, &definition, "directory")
        .await
        .unwrap();
    let lock = runtime.lock(&format!("mount-config:{}", row.id)).await;
    let (_client, server) = std::os::unix::net::UnixStream::pair().unwrap();
    let task_runtime = runtime.clone();
    let task_owner = owner.id.clone();
    let task_id = row.id.clone();
    let task = tokio::spawn(async move {
        task_runtime
            .connect_mount_source(&task_owner, &task_id, server, 1, None, false, 1)
            .await
    });
    tokio::task::yield_now().await;
    assert!(!task.is_finished());
    let mut updated = definition;
    updated.include = vec!["**".into()];
    firemage_queries::update_mount(
        &runtime.db,
        &owner.id,
        &row.id,
        &MountUpdate {
            revision: 1,
            definition: updated,
        },
        "directory",
        &Default::default(),
    )
    .await
    .unwrap();
    drop(lock);
    let error = task.await.unwrap().unwrap_err().to_string();
    assert!(error.contains("mount definition changed"), "{error}");
    assert!(runtime.mount_workers.lock().await.is_empty());
    assert!(!directory.path().join("mount-state").exists());
}
