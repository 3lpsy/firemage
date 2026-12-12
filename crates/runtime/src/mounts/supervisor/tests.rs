use super::state::{Outcome, PassOptions, Supervisor};
use crate::{Runtime, guest_control::MountRunIdentity};
use firemage_mount_types::MountRunPhase;
use std::{collections::BTreeMap, sync::Arc, time::Duration};
use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;

#[tokio::test]
async fn a_previous_completion_cannot_release_a_new_required_pass() {
    let runtime = Runtime::new(
        firemage_queries::connect("sqlite::memory:").await.unwrap(),
        Default::default(),
    );
    let (commands, _input) = mpsc::channel(1);
    let (publish, states) = watch::channel(BTreeMap::from([(
        "project".into(),
        ("old".into(), Outcome::Committed),
    )]));
    let supervisor = Arc::new(Supervisor {
        run: MountRunIdentity {
            run_token: uuid::Uuid::new_v4().to_string(),
            phase: MountRunPhase::Active,
            control_version: 2,
            boot_bindings: vec![],
            current_bindings: vec![],
            pid: std::process::id() as i32,
            process_start: "current".into(),
        },
        cancelled: CancellationToken::new(),
        commands,
        states,
        task: Default::default(),
        bindings: Default::default(),
        admitted: Default::default(),
    });
    let requests = BTreeMap::from([("project".into(), "new".into())]);
    let mut waiting = Box::pin(runtime.await_mount_bindings(
        &supervisor,
        &requests,
        tokio::time::Instant::now() + Duration::from_secs(1),
    ));
    assert!(
        tokio::time::timeout(Duration::from_millis(20), waiting.as_mut())
            .await
            .is_err()
    );
    publish.send_replace(BTreeMap::from([(
        "project".into(),
        ("new".into(), Outcome::Committed),
    )]));
    waiting.await.unwrap();
    publish.send_replace(BTreeMap::from([(
        "project".into(),
        (
            "new".into(),
            Outcome::Failed(firemage_mount_types::MountErrorCode::Removed),
        ),
    )]));
    assert!(
        runtime
            .await_mount_bindings(
                &supervisor,
                &requests,
                tokio::time::Instant::now() + Duration::from_secs(1)
            )
            .await
            .is_err()
    );
}

#[tokio::test]
async fn duplicate_background_recovery_is_bounded_before_queue_admission_and_keeps_vm_running() {
    use axum::{Json, Router, routing::get};
    use firemage_guest_control_protocol::Binding;
    use firemage_mount_types::GuestAttachmentConfig;
    use tokio::io::AsyncReadExt;

    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "operator".into(), None, true, None)
        .await
        .unwrap();
    let runtime = Runtime::new(
        db.clone(),
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            allow_trusted_vms: Some(true),
            mount_policy: Some(firemage_config::MountHostPolicy {
                allow_remote: true,
                worker_uid: Some(65534),
                worker_gid: Some(65534),
                ..Default::default()
            }),
            ..Default::default()
        },
    );
    let mut attachments = vec![];
    for n in 0..32 {
        let definition = serde_json::from_value(serde_json::json!({"name":format!("mount-{n}"),
            "source":{"kind":"remote","endpoint_id":format!("offline-{n}")}}))
        .unwrap();
        let mount = runtime.create_mount(&owner.id, definition).await.unwrap();
        attachments
            .push(serde_json::json!({"mount_id":mount.id,"guest_path":format!("/mount-{n}")}));
    }
    let spec: firemage_wire::VmSpec = serde_json::from_value(serde_json::json!({
        "name":"queued", "security":{"mode":"trusted"}, "mounts":attachments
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
    let process_start = firemage_runtime_process::identity(pid).unwrap();
    firemage_queries::set_process(&db, &row.id, pid, process_start.clone())
        .await
        .unwrap();
    let row = firemage_queries::vm(&db, &owner.id, &row.id).await.unwrap();
    let mut row = firemage_queries::set_vm_state(&db, row, "running", None, Some(pid))
        .await
        .unwrap();
    let bindings = spec
        .mounts
        .iter()
        .map(|attachment| Binding {
            generation: 1,
            config: GuestAttachmentConfig {
                include: firemage_mount_types::default_include_patterns(),
                attachment: attachment.clone(),
                limits: Default::default(),
                ignore: vec![],
            },
        })
        .collect::<Vec<_>>();
    let token = uuid::Uuid::new_v4().to_string();
    runtime
        .restore_guest_boot_snapshot(
            &row.id,
            &serde_json::json!({
                "version":2,"pid":pid,"process_start":process_start,"vsock":true,"control":true,
                "status":{"generation":1,"mounts":bindings,"freezer":true,"terminal":false,
                    "terminal_available":false,"missing":[]},
                "mount_run":{"run_token":token,"phase":"active","control_version":2,
                    "boot_bindings":[],"freeze_owner":null}
            }),
        )
        .unwrap();
    let (commands, mut input) = mpsc::channel(32);
    let (_, states) = watch::channel(BTreeMap::new());
    let supervisor = Arc::new(Supervisor {
        run: MountRunIdentity {
            phase: MountRunPhase::Preparing,
            ..runtime.guest_mount_run_identity(&row).unwrap().unwrap()
        },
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
    let job_spec = serde_json::from_value(serde_json::json!({
        "name": spec.name, "kind": "job", "security": {"mode": "trusted"},
        "mounts": spec.mounts
    }))
    .unwrap();
    runtime
        .enqueue_mount_bindings(
            &supervisor,
            &row,
            &job_spec,
            &bindings[..1],
            PassOptions::default(),
        )
        .await
        .unwrap();
    let active_retry = input.try_recv().unwrap();
    assert_eq!(active_retry[0].run.phase, MountRunPhase::Active);
    assert!(
        !active_retry[0].reset_baseline,
        "an active Job retry reused the supervisor's Preparing phase and discarded its baseline"
    );
    supervisor.admitted.lock().unwrap().clear();
    for binding in &bindings {
        runtime
            .enqueue_mount_bindings(
                &supervisor,
                &row,
                &spec,
                std::slice::from_ref(binding),
                PassOptions::default(),
            )
            .await
            .unwrap();
    }
    assert_eq!(input.len(), 32);
    for _ in 0..100 {
        runtime.queue_vm_mount_recovery(&row, &spec).await.unwrap();
    }
    assert_eq!(
        input.len(),
        32,
        "duplicate recovery consumed another admission slot"
    );
    assert_eq!(supervisor.admitted.lock().unwrap().len(), bindings.len());
    assert!(
        runtime
            .enqueue_mount_bindings(
                &supervisor,
                &row,
                &spec,
                &bindings,
                PassOptions {
                    deadline: Some(tokio::time::Instant::now() + Duration::from_secs(1)),
                    ..Default::default()
                }
            )
            .await
            .is_err(),
        "a fresh Blocking pass incorrectly borrowed previous admission"
    );
    let listener = tokio::net::UnixListener::bind(&row.socket).unwrap();
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            Router::new().route(
                "/",
                get(|| async { Json(serde_json::json!({"state":"Running"})) }),
            ),
        )
        .await
        .unwrap()
    });
    let (host, mut peer) = tokio::net::UnixStream::pair().unwrap();
    let _shell = runtime.track_shell_connection(&row.id, host).unwrap();
    for _ in 0..3 {
        row = runtime.refresh(row).await.unwrap();
        assert_eq!(row.state, "running");
        assert_eq!(row.pid, Some(pid));
        assert!(
            row.error.is_none(),
            "duplicate recovery generated a mount error"
        );
    }
    assert!(
        tokio::time::timeout(Duration::from_millis(20), peer.read(&mut [0; 1]))
            .await
            .is_err(),
        "mount recovery closed a healthy shell session"
    );
    assert_eq!(input.len(), 32);
    while let Ok(batch) = input.try_recv() {
        assert_eq!(batch.len(), 1);
    }
    runtime.mount_supervisors.lock().unwrap().remove(&row.id);
    server.abort();
}

mod shutdown;
