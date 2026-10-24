use crate::{Runtime, mounts::StartMode};
use firemage_guest_control_protocol::{Command, MountCapabilities, Request, Response, Status};
use firemage_mount_types::{MountRunPhase, VmMountStatus};
use firemage_orm::vms;
use firemage_wire::VmSpec;
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{UnixListener, UnixStream},
};

#[path = "pause_recovery_tests.rs"]
mod pause_recovery_tests;

struct Fixture {
    _directory: tempfile::TempDir,
    runtime: Runtime,
    row: vms::Model,
    spec: VmSpec,
    listener: UnixListener,
}

impl Fixture {
    async fn new() -> Self {
        Self::with_pid(std::process::id() as i32).await
    }

    async fn with_pid(pid: i32) -> Self {
        let directory = tempfile::tempdir_in("/tmp").unwrap();
        let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
        let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
            .await
            .unwrap();
        let spec: VmSpec = serde_json::from_value(serde_json::json!({
            "name":"admission", "security":{"mode":"trusted"},
            "rootfs":{"kind":"oci","image":"example/guest:1","size_mib":128},
            "guest_agent":true
        }))
        .unwrap();
        let row = firemage_queries::insert_vm(
            &db,
            &owner.id,
            "admission",
            serde_json::to_string(&spec).unwrap(),
            "/unused.sock".into(),
        )
        .await
        .unwrap();
        firemage_queries::set_process(&db, &row.id, pid, crate::process::identity(pid).unwrap())
            .await
            .unwrap();
        let row = firemage_queries::vm(&db, &owner.id, &row.id).await.unwrap();
        let runtime = Runtime::new(
            db,
            firemage_config::Server {
                data_dir: Some(directory.path().into()),
                ..Default::default()
            },
        );
        runtime.prepare_shell_directory(&row, &spec).await.unwrap();
        runtime.record_guest_boot(&row, &spec).await.unwrap();
        let listener = UnixListener::bind(runtime.shell_socket(&row, &spec)).unwrap();
        Self {
            _directory: directory,
            runtime,
            row,
            spec,
            listener,
        }
    }
}

async fn request(listener: &UnixListener) -> (UnixStream, Request) {
    let (mut stream, _) = listener.accept().await.unwrap();
    let expected = format!("CONNECT {}\n", firemage_guest_control_protocol::PORT);
    let mut connect = vec![0; expected.len()];
    stream.read_exact(&mut connect).await.unwrap();
    assert_eq!(connect, expected.as_bytes());
    stream.write_all(b"OK 1\n").await.unwrap();
    let length = stream.read_u32().await.unwrap() as usize;
    assert!(length <= firemage_guest_control_protocol::MAX_FRAME_BYTES);
    let mut bytes = vec![0; length];
    stream.read_exact(&mut bytes).await.unwrap();
    let request = firemage_guest_control_protocol::decode(&bytes).unwrap();
    (stream, request)
}

fn response(request: &Request) -> Response {
    Response {
        version: request.version,
        request_id: request.request_id.clone(),
        status: Status::default(),
        error: None,
        usb: None,
        mount_capabilities: matches!(request.command, Command::MountCapabilities)
            .then(MountCapabilities::current),
        mount_progress: request.command.is_mount_v2().then(|| VmMountStatus {
            phase: MountRunPhase::Preparing,
            run_token: match &request.command {
                Command::AdoptRun { run_token, .. } => Some(run_token.clone()),
                _ => None,
            },
            ..Default::default()
        }),
        shutdown: None,
    }
}

async fn write_response(stream: &mut UnixStream, response: &Response) {
    let bytes = firemage_guest_control_protocol::encode(response).unwrap();
    stream.write_u32(bytes.len() as u32).await.unwrap();
    stream.write_all(&bytes).await.unwrap();
}

async fn reply(stream: &mut UnixStream, request: &Request) {
    write_response(stream, &response(request)).await;
}

#[tokio::test]
async fn transient_capability_eof_cannot_make_ready_status_prove_incompatibility() {
    let fixture = Fixture::new().await;
    let commands = Arc::new(Mutex::new(Vec::new()));
    let observed = commands.clone();
    let listener = fixture.listener;
    let guest = tokio::spawn(async move {
        let (stream, first) = request(&listener).await;
        assert!(matches!(first.command, Command::MountCapabilities));
        observed.lock().unwrap().push("capabilities-eof");
        drop(stream);
        loop {
            let (mut stream, next) = request(&listener).await;
            let command = match next.command {
                Command::MountCapabilities => "capabilities",
                Command::Status => "status",
                Command::AdoptRun { .. } => "adopt",
                _ => panic!("unexpected admission command"),
            };
            observed.lock().unwrap().push(command);
            reply(&mut stream, &next).await;
            if command == "adopt" {
                break;
            }
        }
    });
    let result = tokio::time::timeout(
        Duration::from_secs(5),
        fixture
            .runtime
            .mounts_prepare_run(&fixture.row, &fixture.spec, StartMode::Initial),
    )
    .await
    .unwrap();
    guest.abort();
    let _ = guest.await;
    assert!(
        result.is_ok(),
        "admission rejected: {:?}; commands={:?}",
        result.as_ref().err().map(|error| format!("{error:#}")),
        commands.lock().unwrap()
    );
    let identity = result.unwrap().unwrap();
    assert_eq!(identity.pid, fixture.row.pid.unwrap());
    assert_eq!(
        &*commands.lock().unwrap(),
        &["capabilities-eof", "capabilities", "status", "adopt"]
    );
    assert_eq!(
        fixture
            .runtime
            .guest_mount_run_identity(&fixture.row)
            .unwrap()
            .unwrap()
            .run_token,
        identity.run_token
    );
}

#[tokio::test]
async fn incomplete_header_and_body_retry_without_adopting_unverified_state() {
    for partial in [vec![0, 0], vec![0, 0, 0, 4, b'{']] {
        let fixture = Fixture::new().await;
        let listener = fixture.listener;
        let guest = tokio::spawn(async move {
            let (mut stream, first) = request(&listener).await;
            assert!(matches!(first.command, Command::MountCapabilities));
            stream.write_all(&partial).await.unwrap();
            drop(stream);
            for expected in ["capabilities", "status", "adopt"] {
                let (mut stream, next) = request(&listener).await;
                assert_eq!(command_name(&next.command), expected);
                reply(&mut stream, &next).await;
            }
        });
        let run = tokio::time::timeout(
            Duration::from_secs(5),
            fixture
                .runtime
                .mounts_prepare_run(&fixture.row, &fixture.spec, StartMode::Initial),
        )
        .await
        .unwrap()
        .unwrap()
        .unwrap();
        guest.await.unwrap();
        assert_eq!(run.pid, fixture.row.pid.unwrap());
    }
}

fn command_name(command: &Command) -> &'static str {
    match command {
        Command::MountCapabilities => "capabilities",
        Command::Status => "status",
        Command::AdoptRun { .. } => "adopt",
        _ => panic!("unexpected admission command"),
    }
}

#[tokio::test]
async fn status_eof_requires_a_new_capability_before_adoption() {
    let fixture = Fixture::new().await;
    let listener = fixture.listener;
    let guest = tokio::spawn(async move {
        for expected in ["capabilities", "status"] {
            let (mut stream, next) = request(&listener).await;
            assert_eq!(command_name(&next.command), expected);
            if expected == "status" {
                drop(stream);
                break;
            }
            reply(&mut stream, &next).await;
        }
        for expected in ["capabilities", "status", "adopt"] {
            let (mut stream, next) = request(&listener).await;
            assert_eq!(command_name(&next.command), expected);
            reply(&mut stream, &next).await;
        }
    });
    let result = tokio::time::timeout(
        Duration::from_secs(5),
        fixture
            .runtime
            .mounts_prepare_run(&fixture.row, &fixture.spec, StartMode::Initial),
    )
    .await
    .unwrap();
    guest.await.unwrap();
    assert!(result.unwrap().is_some());
}

#[tokio::test]
async fn capability_timeout_closes_probe_and_retries_current_protocol() {
    let fixture = Fixture::new().await;
    let listener = fixture.listener;
    let guest = tokio::spawn(async move {
        let (mut stream, first) = request(&listener).await;
        assert!(matches!(first.command, Command::MountCapabilities));
        assert_eq!(stream.read(&mut [0]).await.unwrap(), 0);
        for expected in ["capabilities", "status", "adopt"] {
            let (mut stream, next) = request(&listener).await;
            assert_eq!(command_name(&next.command), expected);
            reply(&mut stream, &next).await;
        }
    });
    let result = tokio::time::timeout(
        Duration::from_secs(7),
        fixture
            .runtime
            .mounts_prepare_run(&fixture.row, &fixture.spec, StartMode::Initial),
    )
    .await
    .unwrap();
    guest.await.unwrap();
    assert!(result.unwrap().is_some());
}

#[derive(Clone, Copy, Debug)]
enum InvalidReply {
    Json,
    Oversized,
    Version,
    Request,
    Capabilities,
    MissingCapabilities,
    Progress,
    GuestError,
}

#[tokio::test]
async fn complete_rejections_are_terminal_and_preserve_semantic_causes() {
    for invalid in [
        InvalidReply::Json,
        InvalidReply::Oversized,
        InvalidReply::Version,
        InvalidReply::Request,
        InvalidReply::Capabilities,
        InvalidReply::MissingCapabilities,
        InvalidReply::Progress,
        InvalidReply::GuestError,
    ] {
        let fixture = Fixture::new().await;
        let listener = fixture.listener;
        let guest = tokio::spawn(async move {
            let (mut stream, first) = request(&listener).await;
            assert!(matches!(first.command, Command::MountCapabilities));
            let mut response = response(&first);
            let reason = match invalid {
                InvalidReply::Json => {
                    stream.write_u32(1).await.unwrap();
                    stream.write_all(b"{").await.unwrap();
                    "EOF while parsing"
                }
                InvalidReply::Oversized => {
                    stream
                        .write_u32(firemage_guest_control_protocol::MAX_FRAME_BYTES as u32 + 1)
                        .await
                        .unwrap();
                    "response exceeds limit"
                }
                other => {
                    let reason = match other {
                        InvalidReply::Version => {
                            response.version = 1;
                            "does not match request"
                        }
                        InvalidReply::Request => {
                            response.request_id = "other".into();
                            "does not match request"
                        }
                        InvalidReply::Capabilities => {
                            response
                                .mount_capabilities
                                .as_mut()
                                .unwrap()
                                .mount_protocol_version = 1;
                            "mount helper upgrade required; stop and start the VM with the current guest helper"
                        }
                        InvalidReply::MissingCapabilities => {
                            response.mount_capabilities = None;
                            "lacks current mount control"
                        }
                        InvalidReply::Progress => {
                            response.mount_progress = None;
                            "lacks current mount progress"
                        }
                        InvalidReply::GuestError => {
                            response.error = Some("admission denied".into());
                            "admission denied"
                        }
                        _ => unreachable!(),
                    };
                    write_response(&mut stream, &response).await;
                    reason
                }
            };
            (listener, reason)
        });
        let result = tokio::time::timeout(
            Duration::from_secs(1),
            fixture
                .runtime
                .mounts_prepare_run(&fixture.row, &fixture.spec, StartMode::Initial),
        )
        .await
        .unwrap();
        let (listener, reason) = guest.await.unwrap();
        let error = match result {
            Err(error) => error,
            Ok(_) => panic!("accepted {invalid:?}"),
        };
        assert!(
            error.is::<crate::guest_control::InvalidControlReply>(),
            "{error:#}"
        );
        assert!(error.to_string().contains(reason), "{error:#}");
        assert!(error.chain().count() > 1);
        assert!(
            fixture
                .runtime
                .guest_mount_run_identity(&fixture.row)
                .unwrap()
                .is_none()
        );
        assert!(
            tokio::time::timeout(Duration::from_millis(20), listener.accept())
                .await
                .is_err(),
            "rejection must not probe Status or Adopt"
        );
    }
}

#[tokio::test]
async fn complete_invalid_status_cannot_create_a_saved_run() {
    let fixture = Fixture::new().await;
    let listener = fixture.listener;
    let guest = tokio::spawn(async move {
        let (mut stream, cap) = request(&listener).await;
        reply(&mut stream, &cap).await;
        let (mut stream, status) = request(&listener).await;
        assert!(matches!(status.command, Command::Status));
        let mut response = response(&status);
        response.request_id = "foreign-status".into();
        write_response(&mut stream, &response).await;
        listener
    });
    let result = tokio::time::timeout(
        Duration::from_secs(1),
        fixture
            .runtime
            .mounts_prepare_run(&fixture.row, &fixture.spec, StartMode::Initial),
    )
    .await
    .unwrap();
    let listener = guest.await.unwrap();
    assert!(
        result
            .err()
            .unwrap()
            .is::<crate::guest_control::InvalidControlReply>()
    );
    assert!(
        fixture
            .runtime
            .guest_mount_run_identity(&fixture.row)
            .unwrap()
            .is_none()
    );
    assert!(
        tokio::time::timeout(Duration::from_millis(20), listener.accept())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn cancelling_admission_closes_incomplete_reply_without_saved_run() {
    let fixture = Fixture::new().await;
    let listener = fixture.listener;
    let (admitted, ready) = tokio::sync::oneshot::channel();
    let guest = tokio::spawn(async move {
        let (mut stream, cap) = request(&listener).await;
        assert!(matches!(cap.command, Command::MountCapabilities));
        stream.write_u32(8).await.unwrap();
        stream.write_all(b"{").await.unwrap();
        admitted.send(()).unwrap();
        match stream.read(&mut [0]).await {
            Ok(0) => {}
            Err(error) if error.kind() == std::io::ErrorKind::ConnectionReset => {}
            other => panic!("cancelled stream remained open: {other:?}"),
        }
        listener
    });
    let mut admission = Box::pin(fixture.runtime.mounts_prepare_run(
        &fixture.row,
        &fixture.spec,
        StartMode::Initial,
    ));
    tokio::select! {
        result = &mut admission => panic!("admission settled before cancellation: {}", result.is_ok()),
        result = ready => result.unwrap(),
    }
    drop(admission);
    let listener = tokio::time::timeout(Duration::from_secs(1), guest)
        .await
        .unwrap()
        .unwrap();
    assert!(
        fixture
            .runtime
            .guest_mount_run_identity(&fixture.row)
            .unwrap()
            .is_none()
    );
    assert!(listener.local_addr().is_ok());
}

struct Process(std::process::Child);
impl Process {
    fn new() -> Self {
        Self(
            std::process::Command::new("sleep")
                .arg("20")
                .spawn()
                .unwrap(),
        )
    }
}
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[tokio::test]
async fn foreign_peer_is_terminal_without_any_control_request() {
    let process = Process::new();
    let fixture = Fixture::with_pid(process.0.id() as i32).await;
    let result = tokio::time::timeout(
        Duration::from_secs(1),
        fixture
            .runtime
            .mounts_prepare_run(&fixture.row, &fixture.spec, StartMode::Initial),
    )
    .await
    .unwrap();
    let error = result.err().unwrap();
    assert!(
        error
            .to_string()
            .contains("outside the assigned VM process"),
        "{error:#}"
    );
    let (mut rejected, _) = fixture.listener.accept().await.unwrap();
    assert_eq!(rejected.read(&mut [0]).await.unwrap(), 0);
    assert!(
        fixture
            .runtime
            .guest_mount_run_identity(&fixture.row)
            .unwrap()
            .is_none()
    );
    assert!(crate::process::is_alive(
        fixture.row.pid.unwrap(),
        fixture.row.process_start.as_deref().unwrap()
    ));
}

#[tokio::test]
async fn exited_assigned_process_is_refused_before_control_probe() {
    let mut process = Process::new();
    let fixture = Fixture::with_pid(process.0.id() as i32).await;
    process.0.kill().unwrap();
    process.0.wait().unwrap();
    let result = fixture
        .runtime
        .mounts_prepare_run(&fixture.row, &fixture.spec, StartMode::Initial)
        .await;
    assert!(result.err().unwrap().to_string().contains("process exited"));
    assert!(
        fixture
            .runtime
            .guest_mount_run_identity(&fixture.row)
            .unwrap()
            .is_none()
    );
    assert!(
        tokio::time::timeout(Duration::from_millis(20), fixture.listener.accept())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn permanently_missing_helper_obeys_existing_absolute_admission_deadline() {
    let fixture = Fixture::new().await;
    drop(fixture.listener);
    std::fs::remove_file(fixture.runtime.shell_socket(&fixture.row, &fixture.spec)).unwrap();
    tokio::time::pause();
    let started = tokio::time::Instant::now();
    let result = fixture
        .runtime
        .mounts_prepare_run(&fixture.row, &fixture.spec, StartMode::Initial)
        .await;
    let elapsed = tokio::time::Instant::now() - started;
    // Tokio rounds timer expiry to its next millisecond.
    assert!((Duration::from_secs(90)..=Duration::from_millis(90_001)).contains(&elapsed));
    let error = result.err().unwrap();
    assert!(
        error.to_string().contains("admission timed out"),
        "{error:#}"
    );
    assert!(
        fixture
            .runtime
            .guest_mount_run_identity(&fixture.row)
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn process_exit_after_valid_status_cannot_prepare_or_adopt_a_run() {
    use tokio::io::AsyncBufReadExt;
    let fixture = Fixture::new().await;
    drop(fixture.listener);
    let socket = fixture.runtime.shell_socket(&fixture.row, &fixture.spec);
    std::fs::remove_file(&socket).unwrap();
    let template = response(&Request {
        version: firemage_guest_control_protocol::MOUNT_CONTROL_VERSION,
        request_id: "template".into(),
        expected_generation: 0,
        generation: 0,
        command: Command::MountCapabilities,
    });
    let script = r#"
import json, socket, struct, sys
listener = socket.socket(socket.AF_UNIX)
listener.settimeout(5)
listener.bind(sys.argv[1])
listener.listen()
print('READY', flush=True)
def read_exact(stream, length):
    result = bytearray()
    while len(result) < length:
        part = stream.recv(length - len(result))
        if not part: raise EOFError()
        result.extend(part)
    return result
def receive():
    stream, _ = listener.accept()
    stream.settimeout(5)
    line = bytearray()
    while not line.endswith(b'\n'): line.extend(read_exact(stream, 1))
    stream.sendall(b'OK 1\n')
    length = struct.unpack('!I', read_exact(stream, 4))[0]
    request = json.loads(read_exact(stream, length))
    response = json.loads(sys.argv[2])
    response['version'] = request['version']
    response['request_id'] = request['request_id']
    return stream, request, response
stream, request, response = receive()
assert request['command']['command'] == 'mount_capabilities'
body = json.dumps(response).encode()
stream.sendall(struct.pack('!I', len(body)) + body)
stream.close()
stream, request, response = receive()
assert request['command']['command'] == 'status'
response['mount_capabilities'] = None
response['mount_progress'] = None
body = json.dumps(response).encode()
stream.sendall(struct.pack('!I', len(body)))
print('STATUS', flush=True)
assert sys.stdin.buffer.read(1) == b'X'
stream.sendall(body)
stream.close()
listener.close()
"#;
    let mut guest = tokio::process::Command::new("python3")
        .arg("-c")
        .arg(script)
        .arg(&socket)
        .arg(serde_json::to_string(&template).unwrap())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut output = tokio::io::BufReader::new(guest.stdout.take().unwrap());
    let mut line = String::new();
    tokio::time::timeout(Duration::from_secs(5), output.read_line(&mut line))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(line, "READY\n");
    let pid = guest.id().unwrap() as i32;
    firemage_queries::set_process(
        &fixture.runtime.db,
        &fixture.row.id,
        pid,
        crate::process::identity(pid).unwrap(),
    )
    .await
    .unwrap();
    let row = firemage_queries::vm(&fixture.runtime.db, &fixture.row.owner_id, &fixture.row.id)
        .await
        .unwrap();
    fixture
        .runtime
        .record_guest_boot(&row, &fixture.spec)
        .await
        .unwrap();
    let mut admission = Box::pin(fixture.runtime.mounts_prepare_run(
        &row,
        &fixture.spec,
        StartMode::Initial,
    ));
    line.clear();
    tokio::time::timeout(Duration::from_secs(5), async {
        tokio::select! {
            result = &mut admission => panic!("admission settled before Status body: {}", result.is_ok()),
            result = output.read_line(&mut line) => result.unwrap(),
        }
    }).await.unwrap();
    assert_eq!(line, "STATUS\n");
    guest.stdin.take().unwrap().write_all(b"X").await.unwrap();
    let exit = tokio::time::timeout(Duration::from_secs(5), guest.wait())
        .await
        .unwrap()
        .unwrap();
    assert!(exit.success());
    let result = tokio::time::timeout(Duration::from_secs(1), admission)
        .await
        .unwrap();
    assert!(result.err().unwrap().to_string().contains("process exited"));
    let boot = fixture
        .runtime
        .guest_boot_snapshot(&row.id)
        .unwrap()
        .unwrap();
    assert!(boot.get("mount_run").is_none_or(serde_json::Value::is_null));
}
