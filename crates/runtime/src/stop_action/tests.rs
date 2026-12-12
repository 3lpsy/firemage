use crate::Runtime;
use firemage_wire::{VmAction, VmState, VmStopPhase};

async fn fixture() -> (tempfile::TempDir, Runtime, String, firemage_wire::Vm) {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "stop-observer".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            allow_trusted_vms: Some(true),
            allow_external_vms: Some(true),
            external_socket_roots: Some(vec![directory.path().into()]),
            ..Default::default()
        },
    );
    let vm = runtime
        .define(
            &owner,
            serde_json::from_value(serde_json::json!({
                "name":"stopping", "security":{"mode":"trusted"}
            }))
            .unwrap(),
        )
        .await
        .unwrap();
    (directory, runtime, owner, vm)
}

#[tokio::test]
async fn queued_stop_is_visible_without_vm_lock_and_duplicate_requests_join() {
    let (_directory, runtime, owner, vm) = fixture().await;
    let guard = runtime.lock(&vm.id).await;
    let launch = || {
        let (runtime, owner, id) = (runtime.clone(), owner.clone(), vm.id.clone());
        tokio::spawn(async move { runtime.action(&owner, &id, VmAction::Stop).await })
    };
    let first = launch();
    let visible = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            let row = firemage_queries::vm(&runtime.db, &owner, &vm.id)
                .await
                .unwrap();
            let visible = runtime.view_current(row).unwrap();
            if visible.state == VmState::Stopping {
                break visible;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(visible.stop_operation.unwrap().phase, VmStopPhase::Queued);
    let second = launch();
    drop(guard);
    let (first, second) = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        (
            first.await.unwrap().unwrap(),
            second.await.unwrap().unwrap(),
        )
    })
    .await
    .unwrap();
    assert_eq!(first.state, VmState::Stopped);
    assert_eq!(second.state, VmState::Stopped);
    assert!(first.stop_operation.is_none() && second.stop_operation.is_none());
}

#[tokio::test]
async fn persisted_stopping_intent_terminates_recorded_child_on_recovery() {
    let (_directory, runtime, owner, vm) = fixture().await;
    let child = tokio::process::Command::new("sleep")
        .arg("60")
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let pid = child.id().unwrap() as i32;
    let identity = firemage_runtime_process::identity(pid).unwrap();
    firemage_queries::set_process(&runtime.db, &vm.id, pid, identity.clone())
        .await
        .unwrap();
    runtime.children.lock().await.insert(vm.id.clone(), child);
    let row = firemage_queries::vm(&runtime.db, &owner, &vm.id)
        .await
        .unwrap();
    let row = runtime
        .set_state(row, "stopping", None, Some(pid))
        .await
        .unwrap();
    let row = runtime.refresh(row).await.unwrap();
    assert_eq!(row.state, "stopped");
    assert!(row.pid.is_none());
    assert!(!firemage_runtime_process::is_alive(pid, &identity));
    assert!(runtime.children.lock().await.is_empty());
}

#[tokio::test]
async fn unsupported_external_stop_preserves_observation() {
    let (_directory, runtime, owner, _) = fixture().await;
    let socket = runtime.config.data_dir().join("external.sock");
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let vm = runtime
        .define(
            &owner,
            serde_json::from_value(serde_json::json!({
                "name": "external", "socket": socket, "security": {"mode": "external"}
            }))
            .unwrap(),
        )
        .await
        .unwrap();
    let row = firemage_queries::vm(&runtime.db, &owner, &vm.id)
        .await
        .unwrap();
    runtime.set_state(row, "running", None, None).await.unwrap();
    let error = runtime
        .action(&owner, &vm.id, VmAction::Stop)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("cannot be force-stopped"));
    let row = firemage_queries::vm(&runtime.db, &owner, &vm.id)
        .await
        .unwrap();
    let view = runtime.view_current(row.clone()).unwrap();
    assert_eq!(view.state, VmState::Running);
    assert!(view.stop_operation.is_none());
    drop(listener);
    std::fs::remove_file(socket).unwrap();
    let observed = runtime.refresh(row).await.unwrap();
    assert_eq!(observed.state, "unknown");
}

#[tokio::test]
async fn completed_stop_followers_cannot_join_or_remove_the_next_operation() {
    let (_directory, runtime, owner, vm) = fixture().await;
    let (first, _) = runtime.begin_stop(&vm.id).unwrap();
    let (mut follower, _) = runtime.begin_stop(&vm.id).unwrap();
    first.complete(&Ok(vm.clone()));
    let (next, _) = runtime.begin_stop(&vm.id).unwrap();
    assert!(next.is_leader());
    assert_eq!(follower.wait().await.unwrap().id, vm.id);
    drop(first);
    drop(follower);
    let row = firemage_queries::vm(&runtime.db, &owner, &vm.id)
        .await
        .unwrap();
    let view = runtime.view_current(row).unwrap();
    assert_eq!(view.state, VmState::Stopping);
    assert!(view.stop_operation.is_some());
    next.complete(&Ok(vm));
}

#[tokio::test]
async fn refresh_does_not_complete_a_queued_stop_that_owns_the_vm() {
    let (_directory, runtime, owner, vm) = fixture().await;
    let row = firemage_queries::vm(&runtime.db, &owner, &vm.id)
        .await
        .unwrap();
    let row = runtime
        .set_state(row, "stopping", None, None)
        .await
        .unwrap();
    let (leader, _) = runtime.begin_stop(&vm.id).unwrap();
    let observed = runtime.refresh(row).await.unwrap();
    assert_eq!(observed.state, "stopping");
    assert!(
        runtime
            .view_current(observed)
            .unwrap()
            .stop_operation
            .is_some()
    );
    leader.complete(&Ok(vm));
}

#[tokio::test]
async fn run_conditional_stop_checks_under_lock_and_preserves_a_later_run() {
    use firemage_wire::RunState;
    let (_directory, runtime, owner, _) = fixture().await;
    let vm = runtime
        .define(
            &owner,
            serde_json::from_value(serde_json::json!({
                "name":"job-stop", "kind":"job", "security":{"mode":"trusted"},
                "rootfs":{"kind":"oci","connection":{"route":{"mode":"direct"},"dns":"server"},
                          "image":"example/job:latest","size_mib":128},
                "workload":{"command":["/bin/true"]}
            }))
            .unwrap(),
        )
        .await
        .unwrap();
    let first = firemage_queries::insert_run(&runtime.db, &owner, &vm.id, None)
        .await
        .unwrap();
    let guard = runtime.lock(&vm.id).await;
    let queued = tokio::spawn({
        let (runtime, owner, id, run_id) = (
            runtime.clone(),
            owner.clone(),
            vm.id.clone(),
            first.id.clone(),
        );
        async move {
            runtime
                .action(&owner, &id, VmAction::StopRun { run_id })
                .await
        }
    });
    tokio::task::yield_now().await;
    firemage_queries::set_run_state(
        &runtime.db,
        first.clone(),
        RunState::Stopped,
        None,
        Some(7),
        Some(1),
        None,
    )
    .await
    .unwrap();
    let second = firemage_queries::insert_run(&runtime.db, &owner, &vm.id, None)
        .await
        .unwrap();
    let child = tokio::process::Command::new("sleep")
        .arg("60")
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let pid = child.id().unwrap() as i32;
    let identity = firemage_runtime_process::identity(pid).unwrap();
    firemage_queries::set_process(&runtime.db, &vm.id, pid, identity.clone())
        .await
        .unwrap();
    runtime.children.lock().await.insert(vm.id.clone(), child);
    let row = firemage_queries::vm(&runtime.db, &owner, &vm.id)
        .await
        .unwrap();
    runtime
        .set_state(row, "running", None, Some(pid))
        .await
        .unwrap();
    drop(guard);
    let result = queued.await.unwrap().unwrap();
    assert_eq!(result.state, VmState::Running);
    assert!(result.stop_operation.is_none());
    assert!(firemage_runtime_process::is_alive(pid, &identity));
    assert_eq!(
        firemage_queries::active_run(&runtime.db, &owner, &vm.id)
            .await
            .unwrap()
            .unwrap()
            .id,
        second.id
    );

    for run_id in ["../invalid".to_owned(), uuid::Uuid::new_v4().to_string()] {
        assert!(
            runtime
                .action(&owner, &vm.id, VmAction::StopRun { run_id })
                .await
                .is_err()
        );
        assert!(firemage_runtime_process::is_alive(pid, &identity));
    }
    let other =
        firemage_queries::add_user(&runtime.db, "other-stop-owner".into(), None, false, None)
            .await
            .unwrap();
    assert!(
        runtime
            .action(
                &other.id,
                &vm.id,
                VmAction::StopRun {
                    run_id: second.id.clone()
                }
            )
            .await
            .is_err()
    );
    let stopped = runtime
        .action(
            &owner,
            &vm.id,
            VmAction::StopRun {
                run_id: second.id.clone(),
            },
        )
        .await
        .unwrap();
    assert_eq!(stopped.state, VmState::Stopped);
    assert!(!firemage_runtime_process::is_alive(pid, &identity));
    assert_eq!(
        firemage_queries::run(&runtime.db, &owner, &vm.id, &first.id)
            .await
            .unwrap()
            .exit_code,
        Some(7)
    );
    assert_eq!(
        firemage_queries::run(&runtime.db, &owner, &vm.id, &second.id)
            .await
            .unwrap()
            .state,
        "stopped"
    );
}
