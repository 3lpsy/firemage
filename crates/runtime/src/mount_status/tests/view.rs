use crate::Runtime;
use firemage_guest_control_protocol::{Binding, MOUNT_CONTROL_VERSION, Request, Response, Status};
use firemage_mount_types::*;
use firemage_wire::VmSpec;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[tokio::test]
async fn grant_revoked_while_probe_is_pending_cannot_return_complete() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let mut users = vec![];
    for name in ["owner", "reader"] {
        users.push(
            firemage_queries::add_user(&db, name.into(), None, false, None)
                .await
                .unwrap()
                .id,
        );
    }
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            mount_policy: Some(firemage_config::MountHostPolicy {
                allow_remote: true,
                worker_uid: Some(65534),
                worker_gid: Some(65534),
                ..Default::default()
            }),
            ..Default::default()
        },
    );
    let definition: MountDefinition = serde_json::from_value(serde_json::json!({
        "name":"progress", "source":{"kind":"remote", "endpoint_id":"offline"}
    }))
    .unwrap();
    let mount = runtime
        .create_mount(&users[0], definition.clone())
        .await
        .unwrap();
    firemage_queries::set_mount_grant(
        &runtime.db,
        &users[0],
        &mount.id,
        &firemage_wire::MountGrant {
            user_id: users[1].clone(),
            write: false,
        },
    )
    .await
    .unwrap();
    let spec: VmSpec = serde_json::from_value(serde_json::json!({
        "name":"progress", "security":{"mode":"trusted"},
        "rootfs":{"kind":"oci", "image":"example/guest:1", "size_mib":128},
        "mounts":[{"mount_id":mount.id, "guest_path":"/workspace", "direction":"host-to-vm"}]
    }))
    .unwrap();
    let row = firemage_queries::insert_vm(
        &runtime.db,
        &users[1],
        "progress",
        serde_json::to_string(&spec).unwrap(),
        directory.path().join("api.sock").to_str().unwrap().into(),
    )
    .await
    .unwrap();
    let pid = std::process::id() as i32;
    firemage_queries::set_process(
        &runtime.db,
        &row.id,
        pid,
        firemage_runtime_process::identity(pid).unwrap(),
    )
    .await
    .unwrap();
    let row = firemage_queries::vm(&runtime.db, &users[1], &row.id)
        .await
        .unwrap();
    let row = firemage_queries::set_vm_state(&runtime.db, row, "running", None, Some(pid))
        .await
        .unwrap();
    runtime.record_guest_boot(&row, &spec).await.unwrap();
    let binding = Binding {
        generation: 1,
        config: GuestAttachmentConfig {
            include: firemage_mount_types::default_include_patterns(),
            attachment: spec.mounts[0].clone(),
            limits: definition.limits,
            ignore: definition.ignore,
        },
    };
    let run = runtime
        .prepare_guest_mount_run(
            &row,
            &Status {
                mounts: vec![binding],
                ..Default::default()
            },
        )
        .unwrap();
    runtime
        .record_guest_mount_phase(&row, MountRunPhase::Active, None)
        .unwrap();
    let socket = runtime.shell_socket(&row, &spec);
    std::fs::create_dir_all(socket.parent().unwrap()).unwrap();
    let listener = tokio::net::UnixListener::bind(socket).unwrap();
    let (entered, entering) = tokio::sync::oneshot::channel();
    let (release, released) = tokio::sync::oneshot::channel();
    let guest = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut line = vec![];
        loop {
            let byte = stream.read_u8().await.unwrap();
            if byte == b'\n' {
                break;
            }
            line.push(byte);
        }
        assert_eq!(line, b"CONNECT 1023");
        stream.write_all(b"OK 1023\n").await.unwrap();
        let mut bytes = vec![0; stream.read_u32().await.unwrap() as usize];
        stream.read_exact(&mut bytes).await.unwrap();
        let request: Request = firemage_guest_control_protocol::decode(&bytes).unwrap();
        entered.send(()).unwrap();
        released.await.unwrap();
        let response = Response {
            version: MOUNT_CONTROL_VERSION,
            request_id: request.request_id,
            status: Status::default(),
            error: None,
            usb: None,
            mount_capabilities: None,
            mount_progress: Some(VmMountStatus {
                availability: MountStatusAvailability::Current,
                phase: MountRunPhase::Active,
                run_token: Some(run.run_token.clone()),
                mounts: vec![MountAttachmentStatus {
                    mount_id: mount.id,
                    guest_path: "/workspace".into(),
                    startup: MountStartup::Background,
                    boot_startup: Some(MountStartup::Background),
                    run_token: Some(run.run_token),
                    binding_generation: Some(1),
                    initial: MountInitialState::Complete,
                    health: MountHealth::Healthy,
                    completed_revision: Some(1),
                    completed_at_ms: Some(10),
                    error: None,
                }],
            }),
            shutdown: None,
        };
        let bytes = firemage_guest_control_protocol::encode(&response).unwrap();
        stream.write_u32(bytes.len() as u32).await.unwrap();
        stream.write_all(&bytes).await.unwrap();
    });
    let _vm_guard = runtime.lock(&row.id).await;
    let query = {
        let runtime = runtime.clone();
        let owner = users[1].clone();
        let id = row.id.clone();
        tokio::spawn(async move { runtime.vm_mount_status(&owner, &id).await })
    };
    entering.await.unwrap();
    firemage_queries::revoke_mount_grant(
        &runtime.db,
        &users[0],
        &spec.mounts[0].mount_id,
        &users[1],
    )
    .await
    .unwrap();
    release.send(()).unwrap();
    let status = query.await.unwrap().unwrap();
    assert_eq!(status.availability, MountStatusAvailability::Stale);
    assert_eq!(status.mounts[0].initial, MountInitialState::Pending);
    assert_eq!(status.mounts[0].completed_revision, None);
    assert_eq!(
        status.mounts[0].error.as_ref().unwrap().code,
        MountErrorCode::Removed
    );
    guest.await.unwrap();
}
