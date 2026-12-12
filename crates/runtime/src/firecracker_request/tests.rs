use crate::Runtime;
use axum::{Json, Router, http::Method};
use firemage_wire::{RawRequest, VmAction, VmState};
use serde_json::json;
use std::sync::{Arc, Mutex};

async fn fixture() -> (tempfile::TempDir, Runtime, firemage_orm::vms::Model) {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap();
    let row = firemage_queries::insert_vm(
        &db,
        &owner.id,
        "pending-restore",
        json!({"name":"pending-restore", "security":{"mode":"trusted"}}).to_string(),
        directory.path().join("vmm.sock").to_str().unwrap().into(),
    )
    .await
    .unwrap();
    let row = firemage_queries::set_vm_state(&db, row, "paused", None, None)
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
    (directory, runtime, row)
}

fn resume_request() -> RawRequest {
    RawRequest {
        method: "PATCH".into(),
        path: "/vm".into(),
        body: Some(json!({"state":"Resumed"})),
    }
}

#[tokio::test]
async fn pending_restore_blocks_raw_mutations_but_allows_get() {
    let (_directory, runtime, row) = fixture().await;
    let calls = Arc::new(Mutex::new(Vec::<Method>::new()));
    let received = calls.clone();
    let listener = tokio::net::UnixListener::bind(&row.socket).unwrap();
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            Router::new().fallback(move |method: Method| {
                received.lock().unwrap().push(method);
                async { Json(json!({"state":"Paused"})) }
            }),
        )
        .await
        .unwrap();
    });
    let backup = runtime
        .directory(&row.id)
        .join("restore-backup-interrupted");
    std::fs::create_dir_all(&backup).unwrap();
    // The ordinary raw policy permits Resume for this VM.
    runtime
        .ensure_raw_request(&row, &resume_request())
        .await
        .unwrap();
    let error = runtime
        .firecracker_request(&row.owner_id, &row.id, resume_request())
        .await
        .err()
        .expect("pending restore must refuse raw Resume");
    assert!(error.to_string().contains("incomplete snapshot restore"));
    assert!(calls.lock().unwrap().is_empty());

    let response = runtime
        .firecracker_request(
            &row.owner_id,
            &row.id,
            RawRequest {
                method: "GET".into(),
                path: "/".into(),
                body: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(response.status, 200);
    assert_eq!(response.body, json!({"state":"Paused"}));
    assert_eq!(*calls.lock().unwrap(), vec![Method::GET]);
    assert!(backup.is_dir());

    // Retiring the fixture marker makes the same mutation reach the endpoint.
    std::fs::remove_dir(&backup).unwrap();
    let response = runtime
        .firecracker_request(&row.owner_id, &row.id, resume_request())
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
        1
    );
    server.abort();
}

#[tokio::test]
async fn pending_restore_keeps_stop_available() {
    let (directory, runtime, row) = fixture().await;
    let mut child = crate::vmm_fixture::spawn_with_state(
        std::path::Path::new(&row.socket),
        &directory.path().join("unused-config"),
        "Paused",
    )
    .await;
    let pid = child.id().unwrap() as i32;
    let identity = firemage_runtime_process::identity(pid).unwrap();
    firemage_queries::set_process(&runtime.db, &row.id, pid, identity.clone())
        .await
        .unwrap();
    let backup = runtime
        .directory(&row.id)
        .join("restore-backup-interrupted");
    std::fs::create_dir_all(&backup).unwrap();

    let stopped = runtime
        .action(&row.owner_id, &row.id, VmAction::Stop)
        .await
        .unwrap();
    assert_eq!(stopped.state, VmState::Stopped);
    let persisted = firemage_queries::vm(&runtime.db, &row.owner_id, &row.id)
        .await
        .unwrap();
    assert_eq!(persisted.state, "stopped");
    assert!(persisted.pid.is_none());
    assert!(!firemage_runtime_process::is_alive(pid, &identity));
    child.wait().await.unwrap();
    assert!(
        backup.is_dir(),
        "Stop must preserve the pending disk recovery"
    );
}
