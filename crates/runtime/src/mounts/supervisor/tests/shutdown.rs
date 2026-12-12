use super::super::state::Supervisor;
use crate::Runtime;
use firemage_guest_control_protocol::Binding;
use firemage_mount_types::{GuestAttachmentConfig, MountRunPhase};
use serde_json::json;
use std::{collections::BTreeMap, os::unix::fs::MetadataExt, sync::Arc};
use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;

#[tokio::test]
async fn unknown_shutdown_recovers_only_the_exact_active_run_without_thawing() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "operator".into(), None, true, None)
        .await
        .unwrap();
    let config = firemage_config::Server {
        data_dir: Some(directory.path().into()),
        allow_trusted_vms: Some(true),
        mount_policy: Some(firemage_config::MountHostPolicy {
            allow_remote: true,
            worker_uid: Some(65534),
            worker_gid: Some(65534),
            ..Default::default()
        }),
        ..Default::default()
    };
    let original = Runtime::new(db.clone(), config.clone());
    let mount = original
        .create_mount(
            &owner.id,
            serde_json::from_value(json!({
                "name":"final-write", "source":{"kind":"remote", "endpoint_id":"offline"}
            }))
            .unwrap(),
        )
        .await
        .unwrap();
    let spec: firemage_wire::VmSpec = serde_json::from_value(json!({
        "name":"shutdown", "security":{"mode":"trusted"},
        "mounts":[{"mount_id":mount.id, "guest_path":"/workspace"}]
    }))
    .unwrap();
    let row = firemage_queries::insert_vm(
        &db,
        &owner.id,
        &spec.name,
        serde_json::to_string(&spec).unwrap(),
        directory.path().join("vmm.sock").to_str().unwrap().into(),
    )
    .await
    .unwrap();
    let pid = std::process::id() as i32;
    let start = firemage_runtime_process::identity(pid).unwrap();
    firemage_queries::set_process(&db, &row.id, pid, start.clone())
        .await
        .unwrap();
    let row = firemage_queries::vm(&db, &owner.id, &row.id).await.unwrap();
    let mut row = firemage_queries::set_vm_state(&db, row, "running", None, Some(pid))
        .await
        .unwrap();
    let binding = Binding {
        generation: 1,
        config: GuestAttachmentConfig {
            include: firemage_mount_types::default_include_patterns(),
            attachment: spec.mounts[0].clone(),
            limits: Default::default(),
            ignore: vec![],
        },
    };
    let boot = json!({
        "version":2,"pid":pid,"process_start":start,"vsock":true,"control":true,
        "status":{"generation":1,"mounts":[binding],"freezer":true,"terminal":false,
            "terminal_available":false,"missing":[]},
        "mount_run":{"run_token":uuid::Uuid::new_v4().to_string(),"phase":"active",
            "control_version":2,"boot_bindings":[],"freeze_owner":null}
    });
    std::fs::create_dir_all(original.directory(&row.id)).unwrap();
    original
        .restore_guest_boot_snapshot(&row.id, &boot)
        .unwrap();
    // Keep the original socket identity but leave no API listener, as during an outage.
    drop(std::os::unix::net::UnixListener::bind(&row.socket).unwrap());
    let socket = std::fs::metadata(&row.socket).unwrap();
    let operation = uuid::Uuid::new_v4().to_string();
    let intent = json!({"pid":pid,"process_start":start,
        "socket_device":socket.dev(),"socket_inode":socket.ino(),
        "operation":{"id":operation,"phase":"unconfirmed","requested_at_ms":1}});
    let path = original.directory(&row.id).join("shutdown-request.json");
    crate::edit::durable_write(&path, &serde_json::to_vec(&intent).unwrap()).unwrap();
    drop(original);
    let runtime = Runtime::new(db.clone(), config);
    // Capture queue admission without starting a real worker or changing guest state.
    let (commands, mut input) = mpsc::channel(32);
    let (_, states) = watch::channel(BTreeMap::new());
    let supervisor = Arc::new(Supervisor {
        run: runtime.guest_mount_run_identity(&row).unwrap().unwrap(),
        cancelled: CancellationToken::new(),
        commands,
        states,
        task: Default::default(),
        bindings: Default::default(),
        admitted: Default::default(),
    });
    runtime
        .mount_supervisors
        .lock()
        .unwrap()
        .insert(row.id.clone(), supervisor.clone());
    // The live VMM would otherwise keep `running` through its first failed probes.
    runtime.vmm_tolerance.probes.exhaust(&row.id);
    row = runtime.refresh_for_edit(row).await.unwrap();
    assert_eq!(row.state, "unknown");
    assert!(input.is_empty(), "edit refresh admitted new mount work");
    for _ in 0..2 {
        row = runtime.refresh(row).await.unwrap();
        assert_eq!(row.state, "unknown");
        assert_eq!(
            runtime.shutdown_operation(&row).unwrap().unwrap().id,
            operation
        );
        assert!(runtime.pending_stop_ids().unwrap().is_empty());
    }
    assert_eq!(input.len(), 1, "repeated observation duplicated admission");
    let work = input.try_recv().unwrap().pop().unwrap();
    assert_eq!(work.run.phase, MountRunPhase::Active);
    assert!(!work.restore && !work.reset_baseline && !work.allow_stopping && !work.blocking);
    assert_eq!(
        firemage_queries::vm(&db, &owner.id, &row.id)
            .await
            .unwrap()
            .state,
        "unknown"
    );
    supervisor.admitted.lock().unwrap().clear();

    let frozen = runtime.directory(&row.id).join("mounts-frozen");
    std::fs::write(&frozen, b"preserve").unwrap();
    row = runtime.refresh(row).await.unwrap();
    assert!(input.is_empty());
    assert_eq!(std::fs::read(&frozen).unwrap(), b"preserve");
    std::fs::remove_file(&frozen).unwrap();
    for phase in [MountRunPhase::Suspended, MountRunPhase::Preparing] {
        runtime
            .record_guest_mount_phase(
                &row,
                phase,
                (phase == MountRunPhase::Suspended).then(|| uuid::Uuid::new_v4().to_string()),
            )
            .unwrap();
        row = runtime.refresh(row).await.unwrap();
        assert_eq!(row.state, "unknown");
        assert!(input.is_empty(), "non-active run admitted recovery");
    }
    runtime.restore_guest_boot_snapshot(&row.id, &boot).unwrap();
    let mut stale = boot.clone();
    stale["process_start"] = json!("another-process");
    runtime
        .restore_guest_boot_snapshot(&row.id, &stale)
        .unwrap();
    row = runtime.refresh(row).await.unwrap();
    assert!(input.is_empty(), "a stale saved process admitted recovery");
    runtime.restore_guest_boot_snapshot(&row.id, &boot).unwrap();
    let mut stale = intent.clone();
    stale["socket_inode"] = json!(socket.ino().wrapping_add(1));
    crate::edit::durable_write(&path, &serde_json::to_vec(&stale).unwrap()).unwrap();
    row = runtime.refresh(row).await.unwrap();
    assert!(
        input.is_empty(),
        "a mismatched shutdown intent admitted recovery"
    );
    std::fs::remove_file(&path).unwrap();
    row = runtime.refresh(row).await.unwrap();
    assert!(input.is_empty(), "an ordinary Unknown VM admitted recovery");
    crate::edit::durable_write(&path, &serde_json::to_vec(&intent).unwrap()).unwrap();
    supervisor.cancelled.cancel();
    row = runtime.refresh(row).await.unwrap();
    assert_eq!(
        row.state, "unknown",
        "queue failure changed the observed state"
    );
    assert_eq!(
        runtime.shutdown_operation(&row).unwrap().unwrap().id,
        operation
    );
    assert!(input.is_empty());
    runtime.mount_supervisors.lock().unwrap().remove(&row.id);
}
