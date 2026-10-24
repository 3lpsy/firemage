use crate::Engine;
use firemage_config::Server;
use firemage_wire::{VmAction, VmSpec, VmState};
use serde_json::json;

fn spec(value: serde_json::Value) -> VmSpec {
    serde_json::from_value(value).unwrap()
}

/// Needs `mkfs.ext4`: the Job seed disk is built before the stub VMM exits on start.
#[tokio::test]
async fn open_is_exclusive_and_refresh_all_finalizes_a_finished_job() {
    let directory = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
    let kernel_dir = directory.path().join("kernels");
    std::fs::create_dir(&kernel_dir).unwrap();
    std::fs::write(kernel_dir.join("kernel"), b"kernel").unwrap();
    let config = Server {
        data_dir: Some(directory.path().into()),
        kernel_dir: Some(kernel_dir),
        asset_dir: Some(directory.path().join("assets")),
        firecracker: Some("/usr/bin/python3".into()),
        firecracker_args: Some(vec![format!(
            "{}/../runtime/tests/fixtures/oneshot_vmm.py",
            env!("CARGO_MANIFEST_DIR")
        )]),
        allow_trusted_vms: Some(true),
        ..Default::default()
    };
    let engine = Engine::open(config.clone()).await.unwrap();
    let error = Engine::open(config.clone())
        .await
        .err()
        .expect("second open must fail")
        .to_string();
    assert!(error.contains("another Firemage process"), "{error}");
    let owner = firemage_queries::ensure_direct_owner(&engine.runtime.db)
        .await
        .unwrap();
    let vm = engine
        .runtime
        .define(
            &owner.id,
            spec(json!({
                "name":"job", "kind":"job", "security":{"mode":"trusted"},
                "kernel":{"kind":"kernel","name":"kernel"}
            })),
        )
        .await
        .unwrap();
    std::fs::create_dir_all(engine.runtime.directory(&vm.id)).unwrap();
    std::fs::write(
        engine.runtime.directory(&vm.id).join("rootfs.ext4"),
        b"disk",
    )
    .unwrap();
    engine
        .runtime
        .action(&owner.id, &vm.id, VmAction::start())
        .await
        .unwrap();
    let row = firemage_queries::vm(&engine.runtime.db, &owner.id, &vm.id)
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        while std::fs::read_to_string(format!("/proc/{}/stat", row.pid.unwrap()))
            .is_ok_and(|stat| !stat.rsplit_once(") ").unwrap().1.starts_with("Z "))
        {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    engine.refresh_all().await;
    let vm = engine
        .runtime
        .action(&owner.id, &vm.id, VmAction::Refresh)
        .await
        .unwrap();
    assert_eq!(vm.state, VmState::Stopped);
    let runs = engine.runtime.runs(&owner.id, &vm.id).await.unwrap().runs;
    assert_eq!(runs.len(), 1);
    assert!(runs[0].state.is_terminal() && runs[0].finished_at.is_some());
    drop(engine);
    Engine::open(config).await.unwrap();
}

/// Opening removes private-write temps from the runtime's record directories and nothing else.
#[tokio::test]
async fn open_sweeps_stale_private_write_temps() {
    let directory = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
    let data = directory.path();
    let vm = data.join("vms/00000000-0000-4000-8000-000000000001");
    for dir in ["jailer-identities", "kernels"] {
        std::fs::create_dir_all(data.join(dir)).unwrap();
    }
    std::fs::create_dir_all(vm.join("snapshots")).unwrap();
    let removed = [
        data.join("jailer-identities/00000000-0000-4000-8000-000000000001.a1B2c3.tmp"),
        vm.join("base-stamp.Zx9y8W.tmp"),
        vm.join("snapshots/record.json.q0Rst1.tmp"),
    ];
    // Only `write_private` temp names go: a user snapshot named `*.tmp` stays.
    let kept = [
        data.join("jailer-identities/00000000-0000-4000-8000-000000000002"),
        vm.join("base-stamp"),
        vm.join("snapshots/mysnap.tmp"),
        vm.join("snapshots/memory.v2.tmp"),
        data.join("stray.Zx9y8W.tmp"),
    ];
    for path in removed.iter().chain(&kept) {
        std::fs::write(path, b"x").unwrap();
    }
    let _engine = Engine::open(Server {
        data_dir: Some(data.into()),
        kernel_dir: Some(data.join("kernels")),
        asset_dir: Some(data.join("assets")),
        ..Default::default()
    })
    .await
    .unwrap();
    for path in &removed {
        assert!(!path.exists(), "{}", path.display());
    }
    for path in &kept {
        assert!(path.exists(), "{}", path.display());
    }
}

#[tokio::test]
async fn websocket_recovery_requires_exclusive_engine_ownership() {
    let directory = tempfile::tempdir().unwrap();
    let config = Server {
        data_dir: Some(directory.path().into()),
        asset_dir: Some(directory.path().join("assets")),
        kernel_dir: Some(directory.path().join("kernels")),
        allow_trusted_vms: Some(true),
        ..Default::default()
    };
    let engine = Engine::open(config.clone()).await.unwrap();
    let owner = firemage_queries::ensure_direct_owner(&engine.runtime.db)
        .await
        .unwrap();
    let vm = engine
        .runtime
        .define(
            &owner.id,
            spec(json!({"name":"monitor","security":{"mode":"trusted"}})),
        )
        .await
        .unwrap();
    let event: firemage_wire::NetworkEvent = serde_json::from_value(json!({
        "id":0,"at":1000,"run":null,"kind":"http","proto":"tcp", "src":null,"src_port":null,
        "dst":null,"dst_port":443,"host":"events.example.com","method":"GET","path":"/events",
        "status":101,"rule":null,"verdict":"allowed","reason":null,
        "bytes_in":10,"bytes_out":20,"duration_ms":100,"headers":null,
        "detail":{"protocol":"websocket","websocket":{
            "session_id":"01234567-89ab-cdef-0123-456789abcdef","state":"open","revision":1,
            "started_at_ms":1000,"updated_at_ms":1100
        }}
    }))
    .unwrap();
    firemage_queries::write_websocket_event(
        &engine.runtime.db,
        &owner.id,
        &vm.id,
        None,
        &event,
        true,
    )
    .await
    .unwrap();
    assert!(Engine::open(config.clone()).await.is_err());
    let rows = firemage_queries::network_events(
        &engine.runtime.db,
        &owner.id,
        &vm.id,
        &Default::default(),
    )
    .await
    .unwrap();
    assert_eq!(
        rows.events[0].detail.as_ref().unwrap()["websocket"]["state"],
        "open"
    );
    drop(engine);
    let recovered = Engine::open(config).await.unwrap();
    let rows = firemage_queries::network_events(
        &recovered.runtime.db,
        &owner.id,
        &vm.id,
        &Default::default(),
    )
    .await
    .unwrap();
    assert_eq!(
        rows.events[0].detail.as_ref().unwrap()["websocket"]["state"],
        "interrupted"
    );
    assert_eq!(rows.events[0].bytes_in, 10);
}

/// One VM held by a long operation must not stall the background refresh of the others.
#[tokio::test]
async fn background_refresh_skips_a_busy_vm() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let user = firemage_queries::add_user(&db, "operator".into(), None, true, None)
        .await
        .unwrap();
    let runtime = firemage_runtime::Runtime::new(
        db.clone(),
        Server {
            data_dir: Some(directory.path().into()),
            ..Default::default()
        },
    );
    let mut ids = Vec::new();
    for name in ["busy", "idle"] {
        let vm = runtime
            .define(&user.id, spec(json!({ "name": name })))
            .await
            .unwrap();
        let row = firemage_queries::vm(&db, &user.id, &vm.id).await.unwrap();
        firemage_queries::set_vm_state(&db, row, "running", None, None)
            .await
            .unwrap();
        ids.push(vm.id);
    }
    let _busy = runtime.lock(&ids[0]).await;
    // Waiting on the held lock would hang forever; the bound only absorbs a loaded test host.
    tokio::time::timeout(
        std::time::Duration::from_secs(30),
        crate::refresh_idle(&runtime),
    )
    .await
    .expect("background refresh waited on a busy VM");
    let busy = firemage_queries::vm(&db, &user.id, &ids[0]).await.unwrap();
    let idle = firemage_queries::vm(&db, &user.id, &ids[1]).await.unwrap();
    // No VMM answers, so a refreshed `running` row becomes `unknown`.
    assert_eq!(
        (busy.state.as_str(), idle.state.as_str()),
        ("running", "unknown")
    );
}

#[path = "tests/update_journal_tests.rs"]
mod update_journal_tests;
