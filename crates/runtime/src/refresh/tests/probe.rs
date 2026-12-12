use super::super::probe::{PROBE_MISS_LIMIT, PROBE_MISS_SPAN};
use crate::Runtime;
use axum::{Json, Router, http::StatusCode, routing::get};
use serde_json::json;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[tokio::test]
async fn a_live_vmm_leaves_running_only_after_a_lasting_run_of_failed_probes() {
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
            serde_json::from_value(json!({"name":"probed", "security":{"mode":"trusted"}}))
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
    std::fs::create_dir_all(std::path::Path::new(&row.socket).parent().unwrap()).unwrap();
    let listener = tokio::net::UnixListener::bind(&row.socket).unwrap();
    let answers = Arc::new(AtomicBool::new(true));
    let vmm = answers.clone();
    let app = Router::new().route(
        "/",
        get(move || {
            let vmm = vmm.clone();
            async move {
                if vmm.load(Ordering::SeqCst) {
                    Ok(Json(json!({"state":"Running"})))
                } else {
                    Err(StatusCode::SERVICE_UNAVAILABLE)
                }
            }
        }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let mut row = firemage_queries::set_vm_state(&db, row, "running", None, Some(pid))
        .await
        .unwrap();
    // Shell relays and credential workers end only when the recorded state leaves `running`.
    let recorded = async || {
        let row = firemage_queries::vm(&db, &user.id, &vm.id).await.unwrap();
        row.state
    };
    answers.store(false, Ordering::SeqCst);
    for _ in 1..PROBE_MISS_LIMIT {
        row = runtime.refresh_observed(row).await.unwrap();
        assert_eq!(row.state, "running");
        assert_eq!(recorded().await, "running");
    }
    // An answer ends the run: aged misses from before it no longer count.
    runtime
        .vmm_tolerance
        .probes
        .backdate(&vm.id, PROBE_MISS_SPAN);
    answers.store(true, Ordering::SeqCst);
    row = runtime.refresh_observed(row).await.unwrap();
    answers.store(false, Ordering::SeqCst);
    for _ in 0..PROBE_MISS_LIMIT {
        row = runtime.refresh_observed(row).await.unwrap();
        assert_eq!(
            row.state, "running",
            "a burst of misses is not a lasting run"
        );
    }
    assert_eq!(recorded().await, "running");
    runtime
        .vmm_tolerance
        .probes
        .backdate(&vm.id, PROBE_MISS_SPAN);
    row = runtime.refresh_observed(row).await.unwrap();
    assert_eq!(row.state, "unknown");
    assert_eq!(recorded().await, "unknown");
    assert!(child.try_wait().unwrap().is_none());
    answers.store(true, Ordering::SeqCst);
    assert_eq!(
        runtime.refresh_observed(row).await.unwrap().state,
        "running"
    );
    child.kill().await.unwrap();
    server.abort();
}
