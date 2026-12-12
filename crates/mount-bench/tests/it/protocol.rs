#![allow(unsafe_code)]
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    os::unix::fs::PermissionsExt,
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::mpsc,
    thread::JoinHandle,
    time::Duration,
};

struct Probe {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    stop: mpsc::Sender<()>,
    timer: Option<JoinHandle<()>>,
}
impl Probe {
    fn launch(root: &std::path::Path) -> (Self, Value) {
        let config = root.join("config.json");
        std::fs::write(
            &config,
            serde_json::to_vec(
                &json!({"schema":1,"mode":"protocol","root":root,"direction":"host-to-vm"}),
            )
            .unwrap(),
        )
        .unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_firemage-mount-bench"))
            .arg("--session")
            .arg(config)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
        let pid = child.id();
        let (stop, receiver) = mpsc::channel();
        let timer = std::thread::spawn(move || {
            if matches!(
                receiver.recv_timeout(Duration::from_secs(30)),
                Err(mpsc::RecvTimeoutError::Timeout)
            ) {
                unsafe {
                    libc::kill(pid as i32, libc::SIGKILL);
                }
            }
        });
        let mut probe = Self {
            input: child.stdin.take().unwrap(),
            output: BufReader::new(child.stdout.take().unwrap()),
            child,
            stop,
            timer: Some(timer),
        };
        let hello = probe.read();
        (probe, hello)
    }
    fn read(&mut self) -> Value {
        let mut line = String::new();
        assert_ne!(self.output.read_line(&mut line).unwrap(), 0, "probe exited");
        serde_json::from_str(&line).unwrap()
    }
    fn command(&mut self, command: &str) -> Value {
        writeln!(self.input, "{}", json!({"id":"test","command":command})).unwrap();
        self.input.flush().unwrap();
        self.read()
    }
}
impl Drop for Probe {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(timer) = self.timer.take() {
            let _ = timer.join();
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn remote_process_transfer_recovers_after_peer_death() {
    let root = tempfile::tempdir().unwrap();
    std::fs::set_permissions(root.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::write(
        root.path().join(".firemage-benchmark"),
        b"firemage-mount-bench-v1\n",
    )
    .unwrap();
    for name in ["source", "guest-0", "state"] {
        std::fs::create_dir(root.path().join(name)).unwrap();
    }
    let original: Vec<u8> = (0..65537).map(|n| (n % 251) as u8).collect();
    std::fs::write(root.path().join("source/data"), &original).unwrap();
    let (mut probe, hello) = Probe::launch(root.path());
    let peer = hello["pids"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["role"] == "endpoint")
        .unwrap()["pid"]
        .as_u64()
        .unwrap();
    assert_eq!(probe.command("sync")["result"]["ok"], true);
    assert_eq!(
        std::fs::read(root.path().join("guest-0/data")).unwrap(),
        original
    );
    unsafe {
        assert_eq!(libc::kill(peer as i32, libc::SIGKILL), 0);
    }
    std::fs::write(root.path().join("source/data"), b"changed contents").unwrap();
    assert_eq!(probe.command("sync")["result"]["ok"], false);
    assert_eq!(probe.command("reconnect")["ok"], true);
    assert_eq!(probe.command("sync")["result"]["ok"], true);
    assert_eq!(
        std::fs::read(root.path().join("guest-0/data")).unwrap(),
        b"changed contents"
    );
    assert_eq!(probe.command("shutdown")["ok"], true);
    assert!(probe.child.wait().unwrap().success());
}
