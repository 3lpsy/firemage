use firemage_runtime::Runtime;
use firemage_wire::{RunOverrides, RunState, VmAction, VmState};
use serde_json::json;

/// Job starts against a fake VMM that exits on `InstanceStart`, so every run ends at once.
/// The rootfs is a pre-written external disk, so no seed disk or `mkfs.ext4` is needed.
#[tokio::test]
async fn job_runs_get_fresh_disks_history_and_reject_prepare_and_double_start() {
    let directory = tempfile::tempdir().unwrap();
    let kernel_dir = directory.path().join("kernels");
    std::fs::create_dir(&kernel_dir).unwrap();
    std::fs::write(kernel_dir.join("kernel"), b"kernel").unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let user = firemage_queries::add_user(&db, "operator".into(), None, true, None)
        .await
        .unwrap();
    let runtime = Runtime::new(
        db.clone(),
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            kernel_dir: Some(kernel_dir),
            firecracker: Some("/usr/bin/python3".into()),
            firecracker_args: Some(vec![format!(
                "{}/tests/fixtures/oneshot_vmm.py",
                env!("CARGO_MANIFEST_DIR")
            )]),
            allow_trusted_vms: Some(true),
            ..Default::default()
        },
    );
    let spec = serde_json::from_value(json!({
        "name":"job", "kind":"job", "security":{"mode":"trusted"},
        "kernel":{"kind":"kernel","name":"kernel"}
    }))
    .unwrap();
    let vm = runtime.define(&user.id, spec).await.unwrap();
    std::fs::create_dir_all(runtime.directory(&vm.id)).unwrap();
    std::fs::write(runtime.directory(&vm.id).join("rootfs.ext4"), b"root disk").unwrap();
    for action in [VmAction::Prepare, VmAction::Launch] {
        let error = runtime
            .action(&user.id, &vm.id, action)
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("Job VMs run only through start"), "{error}");
    }
    assert!(
        runtime
            .runs(&user.id, &vm.id)
            .await
            .unwrap()
            .runs
            .is_empty()
    );
    assert!(
        runtime
            .output(&user.id, &vm.id, "firemage/output/result", None)
            .await
            .unwrap_err()
            .to_string()
            .contains("no runs yet")
    );
    let overrides = RunOverrides {
        vcpus: Some(2),
        ..Default::default()
    };
    for attempt in 0..2 {
        let started = runtime
            .action(
                &user.id,
                &vm.id,
                VmAction::Start {
                    overrides: (attempt == 1).then(|| overrides.clone()),
                },
            )
            .await
            .unwrap();
        assert_eq!(started.state, VmState::Running);
        let runs = runtime.runs(&user.id, &vm.id).await.unwrap().runs;
        assert_eq!(started.started_run_id.as_deref(), Some(runs[0].id.as_str()));
        assert_eq!(runs.len(), attempt + 1);
        assert_eq!(runs[0].number as usize, attempt + 1);
        assert_eq!(runs[0].state, RunState::Running);
        let run_dir = runtime.directory(&vm.id).join("runs").join(&runs[0].id);
        assert_eq!(
            std::fs::read(run_dir.join("disk.ext4")).unwrap(),
            b"root disk"
        );
        assert!(run_dir.join("serial.log").is_file() && run_dir.join("firecracker.log").is_file());
        let row = firemage_queries::vm(&db, &user.id, &vm.id).await.unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(3), async {
            while std::fs::read_to_string(format!("/proc/{}/stat", row.pid.unwrap()))
                .is_ok_and(|stat| !stat.rsplit_once(") ").unwrap().1.starts_with("Z "))
            {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        if attempt == 0 {
            // Writes into the finished run's disk never reach the base or the next run.
            std::fs::write(run_dir.join("disk.ext4"), b"run one changed it").unwrap();
            // A stale live state must not block the next start: it refreshes and finalizes run 1.
            let pid = row.pid;
            firemage_queries::set_vm_state(&db, row, "running", None, pid)
                .await
                .unwrap();
            continue;
        }
        assert_eq!(
            runtime
                .action(&user.id, &vm.id, VmAction::Refresh)
                .await
                .unwrap()
                .state,
            VmState::Stopped
        );
        let run = runtime.run(&user.id, &vm.id, &runs[0].id).await.unwrap();
        assert_eq!(run.state, RunState::Stopped);
        assert!(run.finished_at.is_some() && run.disk_bytes > 0);
        assert_eq!(run.overrides.is_some(), attempt == 1);
    }
    assert_eq!(
        std::fs::read(runtime.directory(&vm.id).join("rootfs.ext4")).unwrap(),
        b"root disk"
    );
    let runs = runtime.runs(&user.id, &vm.id).await.unwrap().runs;
    assert_eq!(runs.iter().map(|r| r.number).collect::<Vec<_>>(), [2, 1]);
    let first = runtime.directory(&vm.id).join("runs").join(&runs[1].id);
    assert_eq!(
        std::fs::read(first.join("disk.ext4")).unwrap(),
        b"run one changed it"
    );
    assert_eq!(
        runtime.log_directory(&user.id, &vm.id, None).await.unwrap(),
        runtime.directory(&vm.id).join("runs").join(&runs[0].id)
    );
    assert_eq!(
        runtime
            .log_directory(&user.id, &vm.id, Some(&runs[1].id))
            .await
            .unwrap(),
        first
    );
    assert!(runtime.log_directory("other", &vm.id, None).await.is_err());
    // A live VMM blocks a new start and its run mirrors the VM state; once the socket dies,
    // Stop finalizes the run so nothing stays running without a process.
    let row = firemage_queries::vm(&db, &user.id, &vm.id).await.unwrap();
    let orphan = firemage_queries::insert_run(&db, &user.id, &vm.id, None)
        .await
        .unwrap();
    let _ = std::fs::remove_file(&row.socket);
    let listener = tokio::net::UnixListener::bind(&row.socket).unwrap();
    let server = tokio::spawn(async move {
        let app = axum::Router::new()
            .fallback(|| async { axum::Json(serde_json::json!({"state":"Running"})) });
        axum::serve(listener, app).await.unwrap();
    });
    let error = runtime
        .action(&user.id, &vm.id, VmAction::start())
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("cannot launch from running"), "{error}");
    assert_eq!(
        runtime
            .run(&user.id, &vm.id, &orphan.id)
            .await
            .unwrap()
            .state,
        RunState::Running
    );
    assert!(
        runtime
            .delete_runs(&user.id, &vm.id, std::slice::from_ref(&orphan.id))
            .await
            .unwrap_err()
            .to_string()
            .contains("still active")
    );
    server.abort();
    let _ = server.await;
    assert_eq!(
        runtime
            .action(&user.id, &vm.id, VmAction::Stop)
            .await
            .unwrap()
            .state,
        VmState::Stopped
    );
    let finished = runtime.run(&user.id, &vm.id, &orphan.id).await.unwrap();
    assert_eq!(finished.state, RunState::Stopped);
    assert!(finished.finished_at.is_some());
    // Bulk delete validates every id first: one unknown id leaves all runs in place.
    assert!(
        runtime
            .delete_runs(
                &user.id,
                &vm.id,
                &[runs[1].id.clone(), orphan.vm_id.clone()]
            )
            .await
            .is_err()
    );
    assert!(first.exists());
    assert_eq!(
        runtime
            .delete_runs(&user.id, &vm.id, &[runs[1].id.clone(), orphan.id.clone()])
            .await
            .unwrap(),
        2
    );
    assert!(!first.exists());
    assert_eq!(runtime.runs(&user.id, &vm.id).await.unwrap().runs.len(), 1);
    runtime.delete(&user.id, &vm.id).await.unwrap();
    assert!(
        firemage_queries::runs(&db, &user.id, &vm.id)
            .await
            .unwrap()
            .is_empty()
    );
}
