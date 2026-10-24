use firemage_wire::{OutboundConnection, OutboundRoute};
use sea_orm::{ActiveModelTrait, IntoActiveModel, Set};
use serde_json::json;

#[tokio::test]
async fn cancelled_capture_retains_operation_admission_until_it_finishes() {
    use std::{future::Future, task::Poll, time::Duration};
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "capture-owner".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let runtime = crate::Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            ..Default::default()
        },
    );
    let vm = runtime
        .define(
            &owner,
            serde_json::from_value(json!({"name":"capture"})).unwrap(),
        )
        .await
        .unwrap();
    let locked = runtime.lock(&vm.id).await;
    let mut capture = Box::pin(runtime.save_snapshot(&owner, &vm.id, "cancelled"));
    std::future::poll_fn(|cx| {
        assert!(capture.as_mut().poll(cx).is_pending());
        Poll::Ready(())
    })
    .await;
    drop(capture);
    let mut freeze = Box::pin(runtime.freeze_for_update());
    assert!(
        tokio::time::timeout(Duration::from_millis(20), freeze.as_mut())
            .await
            .is_err()
    );
    drop(locked);
    let _freeze = tokio::time::timeout(Duration::from_secs(5), freeze)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn cancelled_restore_keeps_vm_exclusive_until_cleanup_finishes() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "restore-owner".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let runtime = crate::Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            ..Default::default()
        },
    );
    let vm = runtime
        .define(
            &owner,
            serde_json::from_value(json!({"name":"restore-target"})).unwrap(),
        )
        .await
        .unwrap();
    let library = runtime.lock("snapshot-library").await;
    let restore = tokio::spawn({
        let (runtime, owner, id) = (runtime.clone(), owner.clone(), vm.id.clone());
        async move {
            runtime
                .restore_snapshot(&owner, &id, &uuid::Uuid::new_v4().to_string())
                .await
        }
    });
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while runtime.try_lock(&vm.id).await.is_some() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    restore.abort();
    assert!(restore.await.unwrap_err().is_cancelled());
    assert!(runtime.try_lock(&vm.id).await.is_none());
    drop(library);
    // The missing snapshot fails normally, after which another VM operation may proceed.
    let _vm = tokio::time::timeout(std::time::Duration::from_secs(10), runtime.lock(&vm.id))
        .await
        .unwrap();
    assert!(
        std::fs::read_dir(runtime.directory(&vm.id))
            .unwrap()
            .all(|entry| !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with("restore-stage-"))
    );
}

#[tokio::test]
async fn restore_reauthorizes_current_resource_routes_before_touching_disks() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "restore-owner".into(), None, true, None)
        .await
        .unwrap();
    let runtime = crate::Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            ..Default::default()
        },
    );
    let vault = runtime.secrets().await.unwrap();
    let ca = runtime.egress().await.unwrap().ca_certificate_pem();
    vault.put(&owner.id, "route-ca", &ca).await.unwrap();
    let proxy = runtime.create_upstream_proxy(&owner.id, serde_json::from_value(json!({
        "alias":"restore-proxy", "ca_secret":"route-ca", "proxy":{"url":"https://proxy.example:443"}
    })).unwrap()).await.unwrap();
    let connection = OutboundConnection {
        route: OutboundRoute::Proxy {
            proxy: proxy.id.clone(),
        },
        dns: None,
    };
    let spec = serde_json::from_value(json!({"name":"restore-target", "rootfs":{
        "kind":"remote", "url":"https://origin.example/rootfs", "sha256":"a".repeat(64), "connection":connection
    }}))
    .unwrap();
    let vm = runtime.define(&owner.id, spec).await.unwrap();
    let row = firemage_queries::vm(&runtime.db, &owner.id, &vm.id)
        .await
        .unwrap();
    let spec = serde_json::from_str(&row.spec).unwrap();
    runtime.ensure_restore_admission(&row, &spec).await.unwrap();
    let disk = runtime.directory(&vm.id).join("rootfs.ext4");
    std::fs::create_dir_all(disk.parent().unwrap()).unwrap();
    std::fs::write(&disk, b"current disk").unwrap();

    // A saved VM route must resolve current trust, even when all snapshot bytes are local.
    vault
        .put(&owner.id, "route-ca", "invalid replacement CA")
        .await
        .unwrap();
    let snapshot_id = uuid::Uuid::new_v4().to_string();
    let error = runtime
        .restore_snapshot(&owner.id, &vm.id, &snapshot_id)
        .await
        .unwrap_err();
    assert!(format!("{error:#}").contains("CA"), "{error:#}");
    assert_eq!(std::fs::read(&disk).unwrap(), b"current disk");
    assert!(
        !std::fs::read_dir(disk.parent().unwrap())
            .unwrap()
            .any(|entry| entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with("restore-stage-"))
    );
    vault.put(&owner.id, "route-ca", &ca).await.unwrap();
    runtime.ensure_restore_admission(&row, &spec).await.unwrap();

    let other = firemage_queries::add_user(&runtime.db, "foreign-owner".into(), None, true, None)
        .await
        .unwrap();
    let mut foreign = row.clone();
    foreign.owner_id = other.id;
    assert!(
        runtime
            .ensure_restore_admission(&foreign, &spec)
            .await
            .is_err()
    );
    let mut disabled = owner.clone().into_active_model();
    disabled.disabled = Set(true);
    disabled.update(&runtime.db).await.unwrap();
    let error = runtime
        .restore_snapshot(&owner.id, &vm.id, &snapshot_id)
        .await
        .unwrap_err();
    assert!(format!("{error:#}").contains("disabled"), "{error:#}");
    assert_eq!(std::fs::read(&disk).unwrap(), b"current disk");
}
