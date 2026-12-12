use super::super::tests::{attached_vm, definition, fixture, running_vmm, update};
use firemage_guest_control_protocol::{Binding, Command, Request, Response, Status};
use firemage_mount_types::{MountRunPhase, VmMountStatus};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::watch;

#[derive(Clone, Copy, Eq, PartialEq)]
enum Replacement {
    Apply,
    Reject,
    Hold,
    Held,
}

async fn guest(
    runtime: &crate::Runtime,
    row: &firemage_orm::vms::Model,
    mode: watch::Sender<Replacement>,
) -> (Arc<Mutex<Status>>, tokio::task::JoinHandle<()>) {
    let spec: firemage_wire::VmSpec = serde_json::from_str(&row.spec).unwrap();
    runtime.prepare_shell_directory(row, &spec).await.unwrap();
    let status = Status {
        generation: 1,
        freezer: true,
        mounts: vec![Binding {
            generation: 1,
            config: runtime
                .guest_attachment_config(&row.owner_id, &spec.mounts[0])
                .await
                .unwrap(),
        }],
        ..Default::default()
    };
    let token = uuid::Uuid::new_v4().to_string();
    runtime.restore_guest_boot_snapshot(&row.id, &serde_json::json!({
        "version":2,"pid":row.pid,"process_start":row.process_start,"vsock":true,"control":true,
        "status":status,"mount_run":{"run_token":token,"phase":"active","control_version":2,
            "boot_bindings":[],"freeze_owner":null}
    })).unwrap();
    let listener = tokio::net::UnixListener::bind(runtime.shell_socket(row, &spec)).unwrap();
    let shared = Arc::new(Mutex::new(status));
    let current = shared.clone();
    let server = tokio::spawn(async move {
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut header = Vec::new();
            while !header.ends_with(b"\n") {
                header.push(stream.read_u8().await.unwrap());
            }
            if header != format!("CONNECT {}\n", firemage_guest_control_protocol::PORT).as_bytes() {
                continue;
            }
            stream.write_all(b"OK 1\n").await.unwrap();
            let length = stream.read_u32().await.unwrap() as usize;
            let mut bytes = vec![0; length];
            stream.read_exact(&mut bytes).await.unwrap();
            let request: Request = firemage_guest_control_protocol::decode(&bytes).unwrap();
            let mut error = None;
            if let Command::ReplaceMounts { bindings } = &request.command {
                let fault = mode.send_replace(Replacement::Apply);
                if fault == Replacement::Hold {
                    mode.send_replace(Replacement::Held);
                    let _ = stream.read_u8().await;
                    continue;
                }
                if fault == Replacement::Reject {
                    error = Some("injected filter rejection".into());
                } else {
                    let mut status = current.lock().unwrap();
                    status.mounts.clone_from(bindings);
                    status.generation = request.generation;
                }
            }
            let response = Response {
                version: request.version,
                request_id: request.request_id.clone(),
                status: current.lock().unwrap().clone(),
                error,
                usb: None,
                mount_capabilities: None,
                mount_progress: request.command.is_mount_v2().then(|| VmMountStatus {
                    availability: firemage_mount_types::MountStatusAvailability::Current,
                    phase: MountRunPhase::Active,
                    run_token: Some(token.clone()),
                    mounts: vec![],
                }),
                shutdown: None,
            };
            let bytes = firemage_guest_control_protocol::encode(&response).unwrap();
            if stream.write_u32(bytes.len() as u32).await.is_ok() {
                let _ = stream.write_all(&bytes).await;
            }
        }
    });
    (shared, server)
}

#[tokio::test]
async fn shared_live_ignore_edit_commits_or_rolls_back_every_guest() {
    for reject in [false, true] {
        let directory = tempfile::tempdir().unwrap();
        let (runtime, owner, mount) = fixture(directory.path()).await;
        let (mut rows, mut servers, mut states, mut modes) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for name in ["one", "two"] {
            let socket = directory.path().join(format!("{name}.sock"));
            servers.push(running_vmm(&socket));
            let row = attached_vm(&runtime, (&owner, name), &mount.id, &socket, "running").await;
            let pid = std::process::id() as i32;
            firemage_queries::set_process(
                &runtime.db,
                &row.id,
                pid,
                firemage_runtime_process::identity(pid).unwrap(),
            )
            .await
            .unwrap();
            let row = firemage_queries::vm_by_id(&runtime.db, &row.id)
                .await
                .unwrap();
            let mode = watch::channel(Replacement::Apply).0;
            let (status, server) = guest(&runtime, &row, mode.clone()).await;
            states.push(status);
            servers.push(server);
            modes.push((row.id.clone(), mode));
            rows.push(row);
        }
        modes.sort_by(|a, b| a.0.cmp(&b.0));
        if reject {
            modes[1].1.send_replace(Replacement::Reject);
        }
        let mut candidate = definition("workstation", &["cache"]);
        candidate.include = vec!["src/*.rs".into()];
        let result = runtime
            .update_mount(&owner, &mount.id, update(1, candidate))
            .await;
        assert_eq!(result.is_ok(), !reject, "{result:?}");
        for state in states {
            assert_eq!(
                state.lock().unwrap().mounts[0].config.include,
                if reject { vec!["**"] } else { vec!["src/*.rs"] }
            );
            assert_eq!(
                state.lock().unwrap().mounts[0].config.ignore,
                if reject {
                    vec![]
                } else {
                    vec!["cache".to_owned()]
                }
            );
        }
        assert!(runtime.catalog_updates().unwrap().is_empty());
        for row in rows {
            runtime.stop_mount_supervisor(&row.id).await.unwrap();
        }
        for server in servers {
            server.abort();
        }
    }
}

#[tokio::test]
async fn stop_cancels_pending_live_ignore_control_and_leaves_recoverable_record() {
    let directory = tempfile::tempdir().unwrap();
    let (runtime, owner, mount) = fixture(directory.path()).await;
    let socket = directory.path().join("vm.sock");
    let vmm = running_vmm(&socket);
    let row = attached_vm(&runtime, (&owner, "one"), &mount.id, &socket, "running").await;
    let pid = std::process::id() as i32;
    firemage_queries::set_process(
        &runtime.db,
        &row.id,
        pid,
        firemage_runtime_process::identity(pid).unwrap(),
    )
    .await
    .unwrap();
    let row = firemage_queries::vm_by_id(&runtime.db, &row.id)
        .await
        .unwrap();
    let (mode, mut observed) = watch::channel(Replacement::Hold);
    let (_, server) = guest(&runtime, &row, mode).await;
    let mut applying = tokio::spawn({
        let (runtime, owner, id) = (runtime.clone(), owner.clone(), mount.id.clone());
        async move {
            runtime
                .update_mount(
                    &owner,
                    &id,
                    update(1, definition("workstation", &["cache"])),
                )
                .await
        }
    });
    tokio::select! {
        result = &mut applying => panic!("mount edit completed before guest control was held: {result:?}"),
        event = tokio::time::timeout(firemage_test_support::STEP_TIMEOUT, observed.wait_for(|mode| *mode == Replacement::Held)) => {
            drop(event.expect("guest did not receive the mount edit").unwrap());
        }
    }
    let (stop, cancelled) = runtime.begin_stop(&row.id).unwrap();
    assert!(cancelled);
    assert!(
        tokio::time::timeout(std::time::Duration::from_secs(2), applying)
            .await
            .unwrap()
            .unwrap()
            .is_err()
    );
    assert!(runtime.try_lock(&row.id).await.is_some());
    assert_eq!(runtime.catalog_updates().unwrap().len(), 1);
    drop(stop);
    runtime.recover_catalog_updates().await.unwrap();
    assert!(runtime.catalog_updates().unwrap().is_empty());
    runtime.stop_mount_supervisor(&row.id).await.unwrap();
    server.abort();
    vmm.abort();
}
