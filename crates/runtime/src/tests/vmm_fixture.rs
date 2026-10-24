use std::{path::Path, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child, Command},
};

// Socket ownership belongs to this disposable process, not the Rust test executable.
const API: &str = r#"
import json, signal, socket, sys
signal.alarm(120)
listener = socket.socket(socket.AF_UNIX)
listener.bind(sys.argv[-1])
listener.listen()
print('ready', flush=True)
while True:
    stream, _ = listener.accept()
    with stream:
        data = stream.recv(65536)
        if data:
            path = data.split(b' ', 2)[1]
            value = json.load(open(sys.argv[1])) if path == b'/vm/config' else {'state': sys.argv[2]}
            body = json.dumps(value).encode()
            stream.sendall(b'HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: ' + str(len(body)).encode() + b'\r\n\r\n' + body)
"#;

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
    let identity = crate::process::identity(pid).unwrap();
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
    let mut child = Command::new("python3")
        .args(["-u", "-c", API])
        .arg(config)
        .arg(state)
        .arg("--api-sock")
        .arg(socket)
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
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
