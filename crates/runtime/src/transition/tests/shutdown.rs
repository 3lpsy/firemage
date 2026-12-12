use super::*;
use firemage_wire::{VmShutdownPhase, VmState};
use std::sync::atomic::Ordering;

#[tokio::test]
async fn accepted_shutdown_survives_restart_and_blocks_mutations_without_stopping_mount_admission()
{
    let vm = fixture("running", "Running", false).await;
    let accepted = vm
        .runtime
        .action(&vm.owner, &vm.id, VmAction::Shutdown)
        .await
        .unwrap();
    assert_eq!(
        accepted.shutdown_operation.as_ref().unwrap().phase,
        VmShutdownPhase::Accepted
    );
    let restarted = Runtime::new(vm.runtime.db.clone(), vm.runtime.config.clone());
    let row = firemage_queries::vm(&restarted.db, &vm.owner, &vm.id)
        .await
        .unwrap();
    assert_eq!(row.state, "running");
    assert_eq!(
        restarted
            .view_current(row.clone())
            .unwrap()
            .shutdown_operation,
        accepted.shutdown_operation
    );
    assert!(restarted.ensure_live_update_active(&vm.id).is_ok());
    assert!(restarted.pending_stop_ids().unwrap().is_empty());
    let repeated = restarted
        .action(&vm.owner, &vm.id, VmAction::Shutdown)
        .await
        .unwrap();
    assert_eq!(repeated.shutdown_operation, accepted.shutdown_operation);
    assert_eq!(vm.shutdown_calls.load(Ordering::SeqCst), 1);
    for action in [
        VmAction::Pause,
        VmAction::Resume,
        VmAction::Metadata { value: json!({}) },
    ] {
        assert!(
            restarted
                .action(&vm.owner, &vm.id, action)
                .await
                .unwrap_err()
                .to_string()
                .contains("shutting down")
        );
    }
    let input = firemage_wire::RawRequest {
        method: "PATCH".into(),
        path: "/vm".into(),
        body: Some(json!({"state":"Paused"})),
    };
    assert!(
        restarted
            .firecracker_request(&vm.owner, &vm.id, input)
            .await
            .err()
            .expect("raw mutation must be refused during shutdown")
            .to_string()
            .contains("shutting down")
    );
    let status = restarted.update_status(&vm.owner, &vm.id).await.unwrap();
    assert!(
        status
            .fields
            .iter()
            .all(|field| field.mode == firemage_wire::VmUpdateMode::Unavailable)
    );
    let (stop, _) = restarted.begin_stop(&vm.id).unwrap();
    let stopping = restarted.view_current(row).unwrap();
    assert_eq!(stopping.state, VmState::Stopping);
    assert!(stopping.shutdown_operation.is_none());
    stop.complete(&Ok(stopping));
}

#[tokio::test]
async fn unconfirmed_intent_is_retained_across_socket_loss_and_duplicate_without_resending() {
    let vm = fixture("running", "Running", false).await;
    let accepted = vm
        .runtime
        .action(&vm.owner, &vm.id, VmAction::Shutdown)
        .await
        .unwrap();
    let path = vm.runtime.directory(&vm.id).join("shutdown-request.json");
    let mut intent: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    intent["operation"]["phase"] = json!("unconfirmed");
    crate::edit::durable_write(&path, &serde_json::to_vec(&intent).unwrap()).unwrap();
    vm._server.abort();
    let row = firemage_queries::vm(&vm.runtime.db, &vm.owner, &vm.id)
        .await
        .unwrap();
    std::fs::remove_file(&row.socket).unwrap();
    let restarted = Runtime::new(vm.runtime.db.clone(), vm.runtime.config.clone());
    // The live VMM would otherwise keep `running` through its first failed probes.
    restarted.vmm_tolerance.probes.exhaust(&vm.id);
    let observed = restarted.refresh(row).await.unwrap();
    assert_eq!(observed.state, "unknown");
    let duplicate = restarted
        .action(&vm.owner, &vm.id, VmAction::Shutdown)
        .await
        .unwrap();
    let operation = duplicate.shutdown_operation.unwrap();
    assert_eq!(operation.phase, VmShutdownPhase::Unconfirmed);
    assert_eq!(operation.id, accepted.shutdown_operation.unwrap().id);
    assert_eq!(duplicate.state, VmState::Unknown);
    assert_eq!(vm.shutdown_calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        std::fs::read(&path).unwrap(),
        serde_json::to_vec(&intent).unwrap()
    );
}

#[tokio::test]
async fn force_stop_and_observed_exit_retire_only_the_completed_shutdown() {
    for force in [false, true] {
        let mut vm = fixture("running", "Running", false).await;
        vm.runtime
            .action(&vm.owner, &vm.id, VmAction::Shutdown)
            .await
            .unwrap();
        vm._server.abort();
        let row = firemage_queries::vm(&vm.runtime.db, &vm.owner, &vm.id)
            .await
            .unwrap();
        std::fs::remove_file(&row.socket).unwrap();
        if !force {
            vm.child.kill().await.unwrap();
        }
        let observed = vm
            .runtime
            .action(
                &vm.owner,
                &vm.id,
                if force {
                    VmAction::Stop
                } else {
                    VmAction::Shutdown
                },
            )
            .await
            .unwrap();
        assert_eq!(observed.state, VmState::Stopped);
        assert!(observed.shutdown_operation.is_none());
        assert!(
            !vm.runtime
                .directory(&vm.id)
                .join("shutdown-request.json")
                .exists()
        );
        assert!(vm.child.wait().await.unwrap().code() != Some(0));
    }
}

#[tokio::test]
async fn lost_shutdown_reply_remains_unconfirmed_and_is_not_resent() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let vm = fixture("running", "Running", false).await;
    vm._server.abort();
    let row = firemage_queries::vm(&vm.runtime.db, &vm.owner, &vm.id)
        .await
        .unwrap();
    std::fs::remove_file(&row.socket).unwrap();
    let listener = tokio::net::UnixListener::bind(&row.socket).unwrap();
    let path = vm.runtime.directory(&vm.id).join("shutdown-request.json");
    let request_path = path.clone();
    let server = tokio::spawn(async move {
        for method in ["GET", "PUT"] {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            loop {
                let mut byte = [0];
                stream.read_exact(&mut byte).await.unwrap();
                request.push(byte[0]);
                assert!(request.len() < 4096);
                if request.ends_with(b"\r\n\r\n") {
                    break;
                }
            }
            let headers = String::from_utf8(request).unwrap();
            assert!(headers.starts_with(method));
            if method == "GET" {
                let body = r#"{"state":"Running"}"#;
                stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
            } else {
                let length = headers
                    .lines()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .map(|n| n.trim().parse::<usize>().unwrap())
                    })
                    .unwrap();
                assert!(length < 256);
                let mut body = vec![0; length];
                stream.read_exact(&mut body).await.unwrap();
                assert_eq!(
                    serde_json::from_slice::<serde_json::Value>(&body).unwrap()["action_type"],
                    "SendCtrlAltDel"
                );
                let intent: serde_json::Value =
                    serde_json::from_slice(&std::fs::read(&request_path).unwrap()).unwrap();
                assert_eq!(intent["operation"]["phase"], "unconfirmed");
                // Closing here loses the HTTP response after the action has been received.
            }
        }
    });
    let error = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        vm.runtime.action(&vm.owner, &vm.id, VmAction::Shutdown),
    )
    .await
    .unwrap()
    .unwrap_err();
    assert!(error.to_string().contains("unconfirmed"));
    server.await.unwrap();
    let saved = std::fs::read(&path).unwrap();
    let restarted = Runtime::new(vm.runtime.db.clone(), vm.runtime.config.clone());
    let duplicate = restarted
        .action(&vm.owner, &vm.id, VmAction::Shutdown)
        .await
        .unwrap();
    assert_eq!(
        duplicate.shutdown_operation.unwrap().phase,
        VmShutdownPhase::Unconfirmed
    );
    assert_eq!(std::fs::read(path).unwrap(), saved);
}

#[tokio::test]
async fn old_process_start_pid_and_socket_records_never_block_a_new_run() {
    let vm = fixture("running", "Running", false).await;
    vm.runtime
        .action(&vm.owner, &vm.id, VmAction::Shutdown)
        .await
        .unwrap();
    let path = vm.runtime.directory(&vm.id).join("shutdown-request.json");
    let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let row = firemage_queries::vm(&vm.runtime.db, &vm.owner, &vm.id)
        .await
        .unwrap();
    for (field, wrong) in [
        ("pid", json!(vm.pid + 1000)),
        ("process_start", json!("old-boot:1")),
        ("socket_inode", json!(0)),
    ] {
        let mut stale = saved.clone();
        stale[field] = wrong;
        crate::edit::durable_write(&path, &serde_json::to_vec(&stale).unwrap()).unwrap();
        assert!(
            vm.runtime
                .view_current(row.clone())
                .unwrap()
                .shutdown_operation
                .is_none()
        );
        assert!(vm.runtime.ensure_shutdown_not_pending(&row).is_ok());
    }
}
