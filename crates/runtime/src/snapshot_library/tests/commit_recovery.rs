use crate::Runtime;
use axum::{Json, Router, http::Method};
use firemage_wire::{RawRequest, VmAction, VmState};
use serde_json::json;
use std::sync::{Arc, Mutex, atomic::Ordering};

fn resume_request() -> RawRequest {
    RawRequest {
        method: "PATCH".into(),
        path: "/vm".into(),
        body: Some(json!({"state":"Resumed"})),
    }
}

fn assert_sync_error(error: anyhow::Error) {
    assert_eq!(
        error
            .downcast_ref::<std::io::Error>()
            .and_then(std::io::Error::raw_os_error),
        Some(libc::EIO),
        "{error:#}"
    );
}

#[tokio::test]
async fn committed_restore_sync_failure_fences_mutations_and_recovery() {
    let root = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap();
    let row = firemage_queries::insert_vm(
        &db,
        &owner.id,
        "committed-restore",
        json!({"name":"committed-restore", "security":{"mode":"trusted"}}).to_string(),
        root.path().join("vmm.sock").to_str().unwrap().into(),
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
    let row = firemage_queries::set_vm_state(&db, row, "unknown", None, Some(pid))
        .await
        .unwrap();
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(root.path().into()),
            allow_trusted_vms: Some(true),
            ..Default::default()
        },
    );
    let directory = runtime.directory(&row.id);
    let backup = directory.join("restore-backup-interrupted");
    let committed = directory.join("restore-committed-interrupted");
    std::fs::create_dir_all(&backup).unwrap();
    std::fs::write(backup.join("rootfs.ext4"), b"original").unwrap();
    std::fs::write(directory.join("rootfs.ext4"), b"restored").unwrap();
    // Model the visible post-rename state; this does not simulate storage power loss.
    std::fs::rename(&backup, &committed).unwrap();

    let calls = Arc::new(Mutex::new(Vec::<Method>::new()));
    let received = calls.clone();
    let listener = tokio::net::UnixListener::bind(&row.socket).unwrap();
    let _server = tokio_util::task::AbortOnDropHandle::new(tokio::spawn(async move {
        axum::serve(
            listener,
            Router::new().fallback(move |method: Method| {
                received.lock().unwrap().push(method);
                async { Json(json!({"state":"Paused"})) }
            }),
        )
        .await
        .unwrap();
    }));
    runtime
        .ensure_raw_request(&row, &resume_request())
        .await
        .unwrap();
    runtime
        .snapshot_commit_sync_failure
        .store(true, Ordering::Relaxed);
    assert_sync_error(
        runtime
            .action(&owner.id, &row.id, VmAction::Resume)
            .await
            .unwrap_err(),
    );
    assert_sync_error(
        runtime
            .firecracker_request(&owner.id, &row.id, resume_request())
            .await
            .err()
            .expect("unconfirmed commit must refuse raw Resume"),
    );
    assert!(calls.lock().unwrap().is_empty());
    runtime
        .firecracker_request(
            &owner.id,
            &row.id,
            RawRequest {
                method: "GET".into(),
                path: "/".into(),
                body: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(*calls.lock().unwrap(), vec![Method::GET]);

    let restarted = Runtime::new(runtime.db.clone(), runtime.config.clone());
    restarted
        .snapshot_commit_sync_failure
        .store(true, Ordering::Relaxed);
    assert_sync_error(restarted.recover_snapshot_work().await.unwrap_err());
    assert_eq!(
        std::fs::read(committed.join("rootfs.ext4")).unwrap(),
        b"original"
    );
    assert_eq!(
        std::fs::read(directory.join("rootfs.ext4")).unwrap(),
        b"restored"
    );
    assert!(!backup.exists());

    // A real backup remains a hard fence even alongside committed cleanup leftovers.
    std::fs::create_dir(&backup).unwrap();
    for failed_sync in [true, false] {
        restarted
            .snapshot_commit_sync_failure
            .store(failed_sync, Ordering::Relaxed);
        let error = restarted
            .firecracker_request(&owner.id, &row.id, resume_request())
            .await
            .err()
            .expect("uncommitted backup must refuse raw Resume");
        assert!(error.to_string().contains("incomplete snapshot restore"));
    }
    assert_eq!(*calls.lock().unwrap(), vec![Method::GET]);
    std::fs::remove_dir(&backup).unwrap();

    let resumed = restarted
        .action(&owner.id, &row.id, VmAction::Resume)
        .await
        .unwrap();
    assert_eq!(resumed.state, VmState::Running);
    let response = restarted
        .firecracker_request(&owner.id, &row.id, resume_request())
        .await
        .unwrap();
    assert_eq!(response.status, 200);
    assert_eq!(
        calls
            .lock()
            .unwrap()
            .iter()
            .filter(|method| **method == Method::PATCH)
            .count(),
        2
    );
    assert!(
        committed.is_dir(),
        "admission must tolerate durable cleanup leftovers"
    );
    std::fs::write(directory.join("rootfs.ext4"), b"later write").unwrap();
    restarted.recover_snapshot_work().await.unwrap();
    assert!(!committed.exists());
    assert_eq!(
        std::fs::read(directory.join("rootfs.ext4")).unwrap(),
        b"later write"
    );
}
