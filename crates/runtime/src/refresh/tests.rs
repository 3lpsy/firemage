use crate::Runtime;
use axum::{Json, Router, routing::get};
use serde_json::json;
use std::sync::Arc;
use tokio::sync::Mutex;

#[tokio::test]
async fn verified_running_vm_preserves_its_process_and_clears_only_mount_diagnostics() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let user = firemage_queries::add_user(&db, "operator".into(), None, true, None)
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
            &user.id,
            serde_json::from_value(json!({
                "name":"mount-state", "security":{"mode":"trusted"}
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
    let mut row = firemage_queries::vm(&db, &user.id, &vm.id).await.unwrap();
    std::fs::create_dir_all(std::path::Path::new(&row.socket).parent().unwrap()).unwrap();
    let listener = tokio::net::UnixListener::bind(&row.socket).unwrap();
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            Router::new().route("/", get(|| async { Json(json!({"state":"Running"})) })),
        )
        .await
        .unwrap();
    });
    let original_spec = row.spec.clone();
    // A missing local root fails recovery before any worker or guest parsing is admitted.
    let mount = firemage_queries::insert_mount(
        &db,
        &user.id,
        &serde_json::from_value(json!({"name":"unavailable", "source":{
            "kind":"local", "path":directory.path().join("missing-root")
        }}))
        .unwrap(),
        "local:1:2",
    )
    .await
    .unwrap();
    let mut spec: serde_json::Value = serde_json::from_str(&row.spec).unwrap();
    spec["mounts"] = json!([{"mount_id":mount.id, "guest_path":"/workspace"}]);
    row = firemage_queries::update_vm_spec(&db, row.clone(), row.name.clone(), spec.to_string())
        .await
        .unwrap();
    row = firemage_queries::set_vm_state(&db, row, "running", None, Some(pid))
        .await
        .unwrap();
    row = runtime.refresh(row).await.unwrap();
    assert_eq!(row.state, "running");
    assert_eq!(row.pid, Some(pid));
    assert!(
        row.error
            .as_deref()
            .unwrap()
            .starts_with("mount synchronization disconnected:")
    );
    assert!(child.try_wait().unwrap().is_none());
    row = firemage_queries::update_vm_spec_live(&db, row.clone(), row.name.clone(), original_spec)
        .await
        .unwrap();
    row = runtime.refresh(row).await.unwrap();
    assert!(row.error.is_none());
    row = firemage_queries::set_vm_state(
        &db,
        row,
        "running",
        Some("unrelated diagnostic".into()),
        Some(pid),
    )
    .await
    .unwrap();
    assert_eq!(
        runtime.refresh(row).await.unwrap().error.as_deref(),
        Some("unrelated diagnostic")
    );
    child.kill().await.unwrap();
    server.abort();
}

#[tokio::test]
async fn jail_verification_racing_exit_stops_but_live_unverified_process_stays_unknown() {
    for exits in [true, false] {
        let directory = tempfile::tempdir().unwrap();
        let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
        let user = firemage_queries::add_user(&db, "operator".into(), None, true, None)
            .await
            .unwrap();
        let runtime = Runtime::new(
            db.clone(),
            firemage_config::Server {
                data_dir: Some(directory.path().into()),
                ..Default::default()
            },
        );
        let vm = runtime
            .define(
                &user.id,
                serde_json::from_value(json!({"name":"exit-race"})).unwrap(),
            )
            .await
            .unwrap();
        let child = tokio::process::Command::new("sleep")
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
        let row = firemage_queries::set_vm_state(&db, row, "running", None, Some(pid))
            .await
            .unwrap();
        std::fs::create_dir_all(std::path::Path::new(&row.socket).parent().unwrap()).unwrap();
        let listener = tokio::net::UnixListener::bind(&row.socket).unwrap();
        let child = Arc::new(Mutex::new(child));
        let server = if exits {
            let child = child.clone();
            tokio::spawn(async move {
                let (stream, _) = listener.accept().await.unwrap();
                drop(listener);
                child.lock().await.kill().await.unwrap();
                reply_once(stream, "Running").await;
            })
        } else {
            let app = Router::new().route("/", get(|| async { Json(json!({"state":"Running"})) }));
            tokio::spawn(async move {
                axum::serve(listener, app).await.unwrap();
            })
        };
        let result = runtime.refresh(row).await.unwrap();
        assert_eq!(result.state, if exits { "stopped" } else { "unknown" });
        assert_eq!(result.error.is_some(), !exits);
        if !exits {
            child.lock().await.kill().await.unwrap();
        }
        server.abort();
    }
}

/// A restart mid-start leaves `starting` rows with no child and often no pid; refresh must
/// settle them (`failed`, the run closed) instead of parking them in `unknown`. A dead
/// socket with nothing recorded is `stopped`; an attached VM keeps its `unknown`.
#[tokio::test]
async fn dead_vm_without_recorded_process_is_finalized_not_unknown() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let user = firemage_queries::add_user(&db, "operator".into(), None, true, None)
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
    let job = runtime
        .define(
            &user.id,
            serde_json::from_value(
                json!({"name":"job","kind":"job","security":{"mode":"trusted"}}),
            )
            .unwrap(),
        )
        .await
        .unwrap();
    let row = firemage_queries::vm(&db, &user.id, &job.id).await.unwrap();
    let row = firemage_queries::set_vm_state(&db, row, "starting", None, None)
        .await
        .unwrap();
    firemage_queries::insert_run(&db, &user.id, &job.id, None)
        .await
        .unwrap();
    let refreshed = runtime.refresh(row).await.unwrap();
    assert_eq!(refreshed.state, "failed");
    assert!(refreshed.error.unwrap().contains("start did not complete"));
    let runs = firemage_queries::runs(&db, &user.id, &job.id)
        .await
        .unwrap();
    assert_eq!(runs[0].state, "failed");
    assert!(runs[0].finished_at.is_some());

    // `starting` with a recorded pid that has since exited is a failed start as well.
    let vm = runtime
        .define(
            &user.id,
            serde_json::from_value(json!({"name":"persistent"})).unwrap(),
        )
        .await
        .unwrap();
    let mut child = tokio::process::Command::new("true").spawn().unwrap();
    let pid = child.id().unwrap() as i32;
    let identity = firemage_runtime_process::identity(pid).unwrap();
    child.wait().await.unwrap();
    firemage_queries::set_process(&db, &vm.id, pid, identity)
        .await
        .unwrap();
    let row = firemage_queries::vm(&db, &user.id, &vm.id).await.unwrap();
    let row = firemage_queries::set_vm_state(&db, row, "starting", None, Some(pid))
        .await
        .unwrap();
    assert_eq!(runtime.refresh(row).await.unwrap().state, "failed");

    // Other states with nothing recorded stay unverified; Stop is the operator's way out.
    let row = firemage_queries::vm(&db, &user.id, &vm.id).await.unwrap();
    let row = firemage_queries::set_vm_state(&db, row, "running", None, None)
        .await
        .unwrap();
    assert_eq!(runtime.refresh(row).await.unwrap().state, "unknown");

    // An attached VM has no process of ours to observe; it stays unknown.
    let socket = directory.path().join("external.sock");
    let row = firemage_queries::insert_vm(
        &db,
        &user.id,
        "external",
        json!({"name":"external","socket":socket,"security":{"mode":"external"}}).to_string(),
        socket.to_str().unwrap().into(),
    )
    .await
    .unwrap();
    let row = firemage_queries::set_vm_state(&db, row, "running", None, None)
        .await
        .unwrap();
    assert_eq!(runtime.refresh(row).await.unwrap().state, "unknown");
}

/// A daemon that died mid-preparation leaves `starting` over an unstarted VMM. It must not
/// become `ready`, which Start would boot without the rest of its configuration.
#[tokio::test]
async fn interrupted_start_over_an_unstarted_vmm_is_stopped_and_failed() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let user = firemage_queries::add_user(&db, "operator".into(), None, true, None)
        .await
        .unwrap();
    let runtime = Runtime::new(
        db.clone(),
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            ..Default::default()
        },
    );
    let vm = runtime
        .define(
            &user.id,
            serde_json::from_value(json!({"name":"half-prepared"})).unwrap(),
        )
        .await
        .unwrap();
    let row = firemage_queries::vm(&db, &user.id, &vm.id).await.unwrap();
    let socket = std::path::Path::new(&row.socket);
    std::fs::create_dir_all(socket.parent().unwrap()).unwrap();
    let mut child = crate::vmm_fixture::spawn_with_state(
        socket,
        &directory.path().join("unused"),
        "Not started",
    )
    .await;
    assert_eq!(
        firemage_firecracker::Firecracker::new(socket)
            .unwrap()
            .state()
            .await
            .unwrap(),
        "Not started"
    );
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
    let row = firemage_queries::set_vm_state(&db, row, "starting", None, Some(pid))
        .await
        .unwrap();
    let refreshed = runtime.refresh(row).await.unwrap();
    assert_eq!(refreshed.state, "failed");
    assert!(refreshed.error.unwrap().contains("start did not complete"));
    assert!(
        child.try_wait().unwrap().is_some(),
        "the half-prepared VMM kept running"
    );
}

// A stale response survives its listener, matching the boundary of an exiting real VMM.
async fn reply_once(mut stream: tokio::net::UnixStream, state: &str) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut request = [0_u8; 4096];
    assert!(stream.read(&mut request).await.unwrap() > 0);
    let body = json!({"state":state}).to_string();
    let response = format!(
        "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(response.as_bytes()).await.unwrap();
}

/// A resting VM is cleaned once per process; later passes over the same row change nothing.
#[tokio::test]
async fn a_cleaned_stopped_vm_is_not_cleaned_again_until_its_row_is_written() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let user = firemage_queries::add_user(&db, "operator".into(), None, true, None)
        .await
        .unwrap();
    let runtime = Runtime::new(
        db.clone(),
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            ..Default::default()
        },
    );
    let vm = runtime
        .define(
            &user.id,
            serde_json::from_value(json!({"name":"resting"})).unwrap(),
        )
        .await
        .unwrap();
    let row = firemage_queries::vm(&db, &user.id, &vm.id).await.unwrap();
    let row = firemage_queries::set_vm_state(&db, row, "stopped", None, None)
        .await
        .unwrap();
    assert!(!runtime.settled_stops.is_settled(&row));
    let row = runtime.refresh_observed(row).await.unwrap();
    assert!(runtime.settled_stops.is_settled(&row));
    assert_eq!(runtime.refresh_observed(row.clone()).await.unwrap(), row);
    let mut edited = row.clone();
    edited.spec = json!({"name":"resting", "description":"edited"}).to_string();
    assert!(!runtime.settled_stops.is_settled(&edited));
    // Every state write, a Start's first among them, ends the settlement.
    let row = runtime.set_state(row, "stopped", None, None).await.unwrap();
    assert!(!runtime.settled_stops.is_settled(&row));
}

mod interrupted_start;
mod probe;
