use crate::Runtime;
use axum::{
    Json, Router,
    http::StatusCode,
    routing::{get, put},
};
use firemage_wire::{VmAction, VmSpec};
use serde_json::json;

mod managed_shutdown;
mod restart;
mod shutdown;

struct Fixture {
    runtime: Runtime,
    owner: String,
    id: String,
    pid: i32,
    shutdown_calls: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    reject_shutdown: std::sync::Arc<std::sync::atomic::AtomicBool>,
    child: tokio::process::Child,
    _server: tokio::task::JoinHandle<()>,
    _directory: tempfile::TempDir,
}

// A recorded `sleep` stands in for the VMM behind a mock API that reports `vmm_state`.
async fn fixture(row_state: &str, vmm_state: &'static str, mounted: bool) -> Fixture {
    // Keep Unix socket paths well below the 108-byte sun_path limit regardless of TMPDIR.
    let directory = tempfile::tempdir_in("/tmp").unwrap();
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
            serde_json::from_value(json!({"name":"vm"})).unwrap(),
        )
        .await
        .unwrap();
    if mounted {
        // No mount worker runs for this attachment, so the freeze barrier fails.
        let definition = serde_json::from_value(
            json!({"name":"workspace", "source":{"kind":"remote", "endpoint_id":"workstation"}}),
        )
        .unwrap();
        let mount = firemage_queries::insert_mount(&db, &user.id, &definition, "remote:test")
            .await
            .unwrap();
        let spec: VmSpec = serde_json::from_value(
            json!({"name":"vm","mounts":[{"mount_id":mount.id,"guest_path":"/workspace"}]}),
        )
        .unwrap();
        let row = firemage_queries::vm(&db, &user.id, &vm.id).await.unwrap();
        firemage_queries::update_vm_spec(
            &db,
            row,
            "vm".into(),
            serde_json::to_string(&spec).unwrap(),
        )
        .await
        .unwrap();
    }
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
    firemage_queries::set_vm_state(&db, row.clone(), row_state, None, Some(pid))
        .await
        .unwrap();
    std::fs::create_dir_all(std::path::Path::new(&row.socket).parent().unwrap()).unwrap();
    let listener = tokio::net::UnixListener::bind(&row.socket).unwrap();
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let reject = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (counter, rejected) = (calls.clone(), reject.clone());
    let app = Router::new()
        .route(
            "/",
            get(move || async move { Json(json!({"state": vmm_state})) }),
        )
        .route(
            "/actions",
            put(move || {
                let (counter, rejected) = (counter.clone(), rejected.clone());
                async move {
                    counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    if rejected.load(std::sync::atomic::Ordering::SeqCst) {
                        StatusCode::INTERNAL_SERVER_ERROR
                    } else {
                        StatusCode::NO_CONTENT
                    }
                }
            }),
        );
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Fixture {
        runtime,
        owner: user.id,
        id: vm.id,
        pid,
        shutdown_calls: calls,
        reject_shutdown: reject,
        child,
        _server: server,
        _directory: directory,
    }
}

// A mounted VM whose freeze fails must stay running with the error, never be stopped.
#[tokio::test]
async fn failed_pause_of_a_mounted_vm_keeps_it_running() {
    let mut vm = fixture("running", "Running", true).await;
    let error = vm
        .runtime
        .action(&vm.owner, &vm.id, VmAction::Pause)
        .await
        .unwrap_err();
    let saved = firemage_queries::vm(&vm.runtime.db, &vm.owner, &vm.id)
        .await
        .unwrap();
    assert_eq!(saved.state, "running", "{error:#}");
    assert!(saved.error.unwrap().contains("pause failed"));
    assert_eq!(saved.pid, Some(vm.pid));
    assert!(
        vm.child.try_wait().unwrap().is_none(),
        "the VMM was stopped"
    );
}

#[tokio::test]
async fn shutdown_of_a_paused_vm_is_refused_and_keeps_it_paused() {
    let vm = fixture("paused", "Paused", false).await;
    let result = vm
        .runtime
        .action(&vm.owner, &vm.id, VmAction::Shutdown)
        .await;
    assert!(result.is_err());
    let saved = firemage_queries::vm(&vm.runtime.db, &vm.owner, &vm.id)
        .await
        .unwrap();
    assert_eq!(saved.state, "paused");
}

#[tokio::test]
async fn shutdown_retries_failed_requests_but_sends_once_per_process() {
    use std::sync::atomic::Ordering;
    let mut vm = fixture("running", "Running", false).await;
    vm.reject_shutdown.store(true, Ordering::SeqCst);
    assert!(
        vm.runtime
            .action(&vm.owner, &vm.id, VmAction::Shutdown)
            .await
            .is_err()
    );
    vm.reject_shutdown.store(false, Ordering::SeqCst);
    let accepted = vm
        .runtime
        .action(&vm.owner, &vm.id, VmAction::Shutdown)
        .await
        .unwrap();
    let duplicate = vm
        .runtime
        .action(&vm.owner, &vm.id, VmAction::Shutdown)
        .await
        .unwrap();
    assert_eq!(duplicate.shutdown_operation, accepted.shutdown_operation);
    assert_eq!(duplicate.state, firemage_wire::VmState::Running);
    assert_eq!(vm.shutdown_calls.load(Ordering::SeqCst), 2);
    vm.child.kill().await.unwrap();
    let next = tokio::process::Command::new("sleep")
        .arg("60")
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let pid = next.id().unwrap() as i32;
    firemage_queries::set_process(
        &vm.runtime.db,
        &vm.id,
        pid,
        firemage_runtime_process::identity(pid).unwrap(),
    )
    .await
    .unwrap();
    vm.runtime
        .action(&vm.owner, &vm.id, VmAction::Shutdown)
        .await
        .unwrap();
    assert_eq!(vm.shutdown_calls.load(Ordering::SeqCst), 3);
}
