use crate::Runtime;
use std::time::Duration;

#[tokio::test]
async fn blocked_idle_source_cleanup_cannot_delay_verified_vmm_exit() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let user = firemage_queries::add_user(&db, "operator".into(), None, true, None)
        .await
        .unwrap();
    let runtime = Runtime::new(
        db.clone(),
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
    let definition = serde_json::from_value(serde_json::json!({
        "name":"workspace", "source":{"kind":"remote", "endpoint_id":"offline"}
    }))
    .unwrap();
    let mount = runtime.create_mount(&user.id, definition).await.unwrap();
    let vm = runtime
        .define(
            &user.id,
            serde_json::from_value(serde_json::json!({
                "name":"vm", "mounts":[{"mount_id":mount.id,"guest_path":"/workspace"}]
            }))
            .unwrap(),
        )
        .await
        .unwrap();
    let mut child = tokio::process::Command::new("sleep")
        .arg("60")
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let pid = child.id().unwrap() as i32;
    firemage_queries::set_process(
        &db,
        &vm.id,
        pid,
        firemage_runtime_process::identity(pid).unwrap(),
    )
    .await
    .unwrap();
    let row = firemage_queries::vm(&db, &user.id, &vm.id).await.unwrap();
    let configuration = runtime.lock(&format!("mount-config:{}", mount.id)).await;
    let stopping = runtime.clone();
    let task = tokio::spawn(async move { stopping.stop_process(&row).await });
    tokio::time::timeout(Duration::from_secs(1), child.wait())
        .await
        .expect("idle source cleanup delayed VMM termination")
        .unwrap();
    tokio::time::timeout(Duration::from_secs(6), task)
        .await
        .expect("idle cleanup exceeded its bounded foreground wait")
        .unwrap()
        .unwrap();
    drop(configuration);
}
