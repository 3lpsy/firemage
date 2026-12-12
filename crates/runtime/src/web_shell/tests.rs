use super::*;
use tokio::io::AsyncWriteExt;

#[tokio::test]
async fn connection_uses_assigned_socket_and_saved_command() {
    let directory = tempfile::tempdir_in("/tmp").unwrap();
    connection_at(directory.path().into(), false).await;
}

#[tokio::test]
async fn compact_guest_socket_binds_at_api_limit_and_preserves_auth_and_cleanup() {
    let directory = tempfile::tempdir_in("/tmp").unwrap();
    let data = data_at_api_limit(directory.path());
    connection_at(data, true).await;
}

fn data_at_api_limit(parent: &std::path::Path) -> PathBuf {
    let data = parent.join("d".repeat(81 - parent.as_os_str().len() - 1));
    assert_eq!(data.as_os_str().len(), 81);
    firemage_runtime_host_checks::ensure_socket_path_fits(&data).unwrap();
    data
}

async fn connection_at(data: PathBuf, compact: bool) {
    use std::os::unix::fs::PermissionsExt;
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap();
    let spec: VmSpec = serde_json::from_value(serde_json::json!({
        "name":"shell", "security":{"mode":"trusted"}, "web_terminal":{"command":["/bin/bash","-i"]}
    }))
    .unwrap();
    let row = firemage_queries::insert_vm(
        &db,
        &owner.id,
        "shell",
        serde_json::to_string(&spec).unwrap(),
        "/unused-api.sock".into(),
    )
    .await
    .unwrap();
    let pid = std::process::id() as i32;
    firemage_queries::set_process(
        &db,
        &row.id,
        pid,
        firemage_runtime_process::identity(pid).unwrap(),
    )
    .await
    .unwrap();
    let row = firemage_queries::vm(&db, &owner.id, &row.id).await.unwrap();
    let row = firemage_queries::set_vm_state(&db, row, "running", None, Some(pid))
        .await
        .unwrap();
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(data),
            ..Default::default()
        },
    );
    runtime.prepare_shell_directory(&row, &spec).await.unwrap();
    let socket = runtime.shell_socket(&row, &spec);
    let parent = socket.parent().unwrap();
    assert_eq!(
        std::fs::metadata(parent).unwrap().permissions().mode() & 0o777,
        0o700
    );
    if compact {
        assert_eq!(socket, runtime.compact_guest_directory(&row.id).join("s"));
        assert!(
            socket.as_os_str().len()
                <= firemage_runtime_host_checks::socket_path(&runtime.config.data_dir())
                    .as_os_str()
                    .len()
        );
        let mut old_api_row = row.clone();
        old_api_row.socket = format!("/sockets/{}.sock", uuid::Uuid::new_v4());
        assert_eq!(runtime.shell_socket(&old_api_row, &spec), socket);
    } else {
        assert_eq!(socket, runtime.directory(&row.id).join("shell/vsock.sock"));
    }
    assert_eq!(runtime.shell_device_path(&row, &spec), socket);
    let mut jailed = spec.clone();
    jailed.security.mode = IsolationMode::Jailed;
    assert_eq!(
        runtime.shell_socket(&row, &jailed),
        runtime.jail_root(&row).join("shell/vsock.sock")
    );
    assert_eq!(
        runtime.shell_device_path(&row, &jailed),
        PathBuf::from(JAILED_SHELL_SOCKET)
    );
    let listener = tokio::net::UnixListener::bind(&socket).unwrap();
    let guest = tokio::spawn(async move {
        let (mut rejected, _) = listener.accept().await.unwrap();
        assert_eq!(
            rejected.read_u8().await.unwrap_err().kind(),
            std::io::ErrorKind::UnexpectedEof
        );
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut request = [0; 13];
        stream.read_exact(&mut request).await.unwrap();
        assert_eq!(&request, b"CONNECT 1024\n");
        stream.write_all(b"OK 1234\n").await.unwrap();
    });
    let mut wrong_peer = row.clone();
    wrong_peer.pid = Some(pid + 1);
    let error = runtime
        .connect_guest(&wrong_peer, &spec, 1024)
        .await
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("outside the assigned VM process"),
        "{error:#}"
    );
    let ephemeral = ShellTarget::Ephemeral;
    assert!(
        runtime
            .connect_shell("another-owner", &row.id, &ephemeral)
            .await
            .is_err()
    );
    // A VM whose workload runs without a PTY has no main process to attach.
    let error = runtime
        .ensure_shell_access(&owner.id, &row.id, &ShellTarget::Main)
        .await
        .unwrap_err();
    assert!(error.is::<NoMainTerminal>(), "{error:#}");
    let (_, spec, _) = runtime
        .connect_shell(&owner.id, &row.id, &ephemeral)
        .await
        .unwrap();
    assert_eq!(spec.web_terminal.unwrap().command, ["/bin/bash", "-i"]);
    guest.await.unwrap();
    firemage_queries::set_vm_state(&runtime.db, row.clone(), "stopped", None, None)
        .await
        .unwrap();
    assert!(
        runtime
            .connect_shell(&owner.id, &row.id, &ephemeral)
            .await
            .is_err()
    );
    let other = runtime.compact_guest_directory("another-vm");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join("preserved"), b"other VM").unwrap();
    runtime.delete(&owner.id, &row.id).await.unwrap();
    assert!(!parent.exists());
    assert!(other.join("preserved").exists());
}

#[tokio::test]
async fn deep_data_directory_defines_plain_oci_and_enables_terminal() {
    let directory = tempfile::tempdir_in("/tmp").unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap();
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(data_at_api_limit(directory.path())),
            allow_trusted_vms: Some(true),
            ..Default::default()
        },
    );
    let mut spec: VmSpec = serde_json::from_value(serde_json::json!({
        "name":"plain", "security":{"mode":"trusted"},
        "rootfs":{"kind":"oci","connection":{"route":{"mode":"direct"},"dns":"server"},"image":"example:test"}
    }))
    .unwrap();
    let plain = runtime.define(&owner.id, spec.clone()).await.unwrap();
    spec.web_terminal = Some(Default::default());
    runtime
        .update(&owner.id, &plain.id, spec.clone())
        .await
        .unwrap();
    runtime.define(&owner.id, spec.clone()).await.unwrap();
    spec.security.mode = IsolationMode::Jailed;
    runtime.define(&owner.id, spec).await.unwrap();
}
