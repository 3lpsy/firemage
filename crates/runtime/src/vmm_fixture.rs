#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "VM setup assertions are shared by integration tests through the vmm-fixture feature."
)]

use std::{path::Path, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child, Command},
};

/// The stand-in VMM serving `config` at `/vm/config` and `state` elsewhere. Socket ownership
/// belongs to this disposable process, not the Rust test executable.
pub fn command(socket: &Path, config: &Path, state: &str) -> Command {
    let mut command = Command::new(firemage_test_support::binary());
    command
        .arg("vmm-api")
        .arg(config)
        .arg(state)
        .arg("--api-sock")
        .arg(socket)
        .stdout(Stdio::piped())
        .kill_on_drop(true);
    command
}

pub async fn spawn(socket: &Path, config: &Path) -> Child {
    spawn_with_state(socket, config, "Running").await
}

/// Serves VM `id`'s API socket as `Running`, `Paused` or `Not started` and records the VM
/// running, paused or ready. Use trusted VMs: refresh verifies a jailed VM's jail.
pub async fn attach(runtime: &crate::Runtime, owner: &str, id: &str, state: &str) -> Child {
    let recorded = match state {
        "Running" => "running",
        "Paused" => "paused",
        "Not started" => "ready",
        other => panic!("unknown stand-in VMM state {other}"),
    };
    let row = firemage_queries::vm(&runtime.db, owner, id).await.unwrap();
    let socket = Path::new(&row.socket);
    let directory = socket.parent().unwrap();
    std::fs::create_dir_all(directory).unwrap();
    let _ = std::fs::remove_file(socket);
    let config = directory.join("vmm-fixture.json");
    std::fs::write(&config, r#"{"network-interfaces":[]}"#).unwrap();
    let child = spawn_with_state(socket, &config, state).await;
    let pid = child.id().unwrap() as i32;
    let identity = firemage_runtime_process::identity(pid).unwrap();
    firemage_queries::set_process(&runtime.db, id, pid, identity)
        .await
        .unwrap();
    let row = firemage_queries::vm(&runtime.db, owner, id).await.unwrap();
    firemage_queries::set_vm_state(&runtime.db, row, recorded, None, Some(pid))
        .await
        .unwrap();
    child
}

pub async fn spawn_with_state(socket: &Path, config: &Path, state: &str) -> Child {
    let mut child = command(socket, config, state).spawn().unwrap();
    let mut ready = String::new();
    tokio::time::timeout(
        Duration::from_secs(5),
        BufReader::new(child.stdout.take().unwrap()).read_line(&mut ready),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(ready.trim(), "ready");
    child
}
