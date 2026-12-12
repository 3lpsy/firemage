//! `vm shell` end to end: the real router and relay, `firemage_client::ShellChannel`, and a fake
//! guest on the VM's shell socket. Needs no guest binary or KVM.
use firemage_client::{Client, ShellEvent};
use firemage_guest_protocol::{ClientMessage, ServerMessage};
use firemage_wire::ShellAttachRequest;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const ORIGIN: &str = "https://console.example.test";

mod added;
mod configured;
mod flow;

struct Fixture {
    db: firemage_queries::DatabaseConnection,
    vm: String,
    api: String,
    session: String,
    socket: PathBuf,
    base: String,
    // Opening and resize frames the fake guest received, in order.
    frames: Arc<Mutex<Vec<ClientMessage>>>,
    _directory: tempfile::TempDir,
}

async fn fixture() -> Fixture {
    fixture_with(serde_json::json!({})).await
}

// `extra` fields are merged into the VM spec, stored as is.
async fn fixture_with(extra: serde_json::Value) -> Fixture {
    // Unix socket paths must fit sun_path, so keep them short.
    let directory = tempfile::Builder::new()
        .prefix("fm-shell")
        .tempdir_in("/tmp")
        .unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap();
    let mut tokens = Vec::new();
    for kind in ["api", "session"] {
        let token = firemage_auth::new_token(kind);
        let hash = firemage_auth::token_hash(&token);
        let expires = firemage_queries::now() + 3600;
        firemage_queries::insert_credential(&db, &owner.id, hash, kind, "test", expires)
            .await
            .unwrap();
        tokens.push(token);
    }
    let mut spec = serde_json::json!({
        "name": "shell", "security": {"mode": "trusted"},
        "web_terminal": {"command": ["/bin/sh", "-i"]}
    });
    for (key, value) in extra.as_object().unwrap() {
        spec[key] = value.clone();
    }
    let row = firemage_queries::insert_vm(&db, &owner.id, "shell", spec.to_string(), "/x".into())
        .await
        .unwrap();
    // The runtime accepts the guest socket only when its peer is the VM process: this test.
    let pid = std::process::id() as i32;
    firemage_queries::set_process(&db, &row.id, pid, process_start(pid))
        .await
        .unwrap();
    let row = firemage_queries::vm(&db, &owner.id, &row.id).await.unwrap();
    firemage_queries::set_vm_state(&db, row.clone(), "running", None, Some(pid))
        .await
        .unwrap();
    let shell = directory.path().join("vms").join(&row.id).join("shell");
    std::fs::create_dir_all(&shell).unwrap();
    let frames = Arc::new(Mutex::new(Vec::new()));
    tokio::spawn(fake_guest(shell.join("vsock.sock"), frames.clone()));
    let config = firemage_config::Server {
        data_dir: Some(directory.path().into()),
        public_url: Some(ORIGIN.into()),
        ..Default::default()
    };
    let app = firemage_server::App::new(firemage_runtime::Runtime::new(db.clone(), config));
    let router = firemage_server::router(app.unwrap());
    let socket = directory.path().join("api.sock");
    let unix = tokio::net::UnixListener::bind(&socket).unwrap();
    tokio::spawn(axum::serve(unix, router.clone()).into_future());
    let tcp = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", tcp.local_addr().unwrap());
    tokio::spawn(axum::serve(tcp, router).into_future());
    Fixture {
        db,
        vm: row.id,
        api: tokens.remove(0),
        session: tokens.remove(0),
        socket,
        base,
        frames,
        _directory: directory,
    }
}

fn process_start(pid: i32) -> String {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
    let started = stat
        .rsplit_once(") ")
        .unwrap()
        .1
        .split_whitespace()
        .nth(19)
        .unwrap()
        .to_owned();
    let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap();
    format!("{}:{started}", boot.trim())
}

// Answers the opening, echoes input, and exits 3 after a resize; a named session answers
// `Detach`. User `legacy` plays a helper that predates `Attach`, `slow` a program that reads
// input late, `abrupt` one that exits during a paste. `List` and `Kill` get one reply.
async fn fake_guest(path: PathBuf, frames: Arc<Mutex<Vec<ClientMessage>>>) {
    let listener = tokio::net::UnixListener::bind(path).unwrap();
    loop {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut request = [0; 13];
        stream.read_exact(&mut request).await.unwrap();
        assert_eq!(&request, b"CONNECT 1024\n");
        stream.write_all(b"OK 1234\n").await.unwrap();
        let opening = read(&mut stream).await;
        let reply = match &opening {
            ClientMessage::List { .. } => ServerMessage::Sessions {
                sessions: vec![session_entry()],
            },
            ClientMessage::Kill { session, .. } if session == "work" => ServerMessage::Killed,
            ClientMessage::Kill { .. } => ServerMessage::Error {
                message: firemage_guest_protocol::NO_SUCH_SESSION.into(),
            },
            ClientMessage::Attach { user, .. } if user.as_deref() == Some("legacy") => {
                ServerMessage::Error {
                    message: "unknown variant `attach`, expected one of `open`".into(),
                }
            }
            ClientMessage::Attach { session, .. } => ServerMessage::Attached {
                session: session.clone(),
                created: session.is_none(),
            },
            _ => ServerMessage::Ready,
        };
        let user = match &opening {
            ClientMessage::Attach { user, .. } => user.clone(),
            _ => None,
        };
        let is_flood =
            matches!(&opening, ClientMessage::Open { command, .. } if command[0] == "/flood");
        frames.lock().unwrap().push(opening);
        write(&mut stream, &reply).await;
        if is_flood {
            flow::flood(&mut stream).await;
            continue;
        }
        match user.as_deref() {
            Some("slow") => slow_echo(&mut stream).await,
            Some("abrupt") => abrupt_exit(stream).await,
            _ => echo(&mut stream, &frames).await,
        }
    }
}

// Echoes input and exits 3 after a resize; answers `Detach`.
async fn echo(stream: &mut tokio::net::UnixStream, frames: &Mutex<Vec<ClientMessage>>) {
    loop {
        match read(stream).await {
            ClientMessage::Input { data } => write(stream, &ServerMessage::Output { data }).await,
            resize @ ClientMessage::Resize { .. } => {
                frames.lock().unwrap().push(resize);
                let exit = ServerMessage::Exit {
                    code: Some(3),
                    signal: None,
                };
                write(stream, &exit).await;
            }
            ClientMessage::Detach => {
                let reason = firemage_guest_protocol::DetachReason::Requested;
                write(stream, &ServerMessage::Detached { reason }).await
            }
            _ => break,
        }
    }
}

// Stops taking input during a paste, which fails the relay's next write, then exits 7.
async fn abrupt_exit(stream: tokio::net::UnixStream) {
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let stream = stream.into_std().unwrap();
    stream.shutdown(std::net::Shutdown::Read).unwrap();
    let mut stream = tokio::net::UnixStream::from_std(stream).unwrap();
    // Draining the buffer wakes the relay's writer, whose write then fails with EPIPE.
    let mut sink = Vec::new();
    stream.read_to_end(&mut sink).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let exit = ServerMessage::Exit {
        code: Some(7),
        signal: None,
    };
    write(&mut stream, &exit).await;
}

const TICKS: usize = 30;

// Writes ticks for 6 s without reading input, longer than a guest write once waited, then
// echoes each input frame after a pause.
async fn slow_echo(stream: &mut tokio::net::UnixStream) {
    for _ in 0..TICKS {
        let data = firemage_guest_protocol::encode_data(b"tick");
        write(stream, &ServerMessage::Output { data }).await;
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    while let ClientMessage::Input { data } = read(stream).await {
        tokio::time::sleep(std::time::Duration::from_millis(2)).await;
        write(stream, &ServerMessage::Output { data }).await;
    }
}

fn session_entry() -> firemage_wire::ShellSession {
    firemage_wire::ShellSession {
        name: "work".into(),
        state: firemage_wire::ShellSessionState::Running,
        attached: false,
        rows: 24,
        cols: 80,
        started: 1,
        program: "/bin/sh".into(),
        user: None,
        exit: None,
    }
}

async fn read(stream: &mut tokio::net::UnixStream) -> ClientMessage {
    let Ok(length) = stream.read_u32().await else {
        return ClientMessage::Close;
    };
    let mut bytes = vec![0; length as usize];
    stream.read_exact(&mut bytes).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

async fn write(stream: &mut tokio::net::UnixStream, message: &ServerMessage) {
    let mut bytes = Vec::new();
    firemage_guest_protocol::write_frame(&mut bytes, message).unwrap();
    stream.write_all(&bytes).await.unwrap();
}

// Input comes back as output, and the resize ends the session with the guest's code.
async fn exercise(client: &Client, vm: &str, request: &ShellAttachRequest) {
    let mut channel = client.shell_channel(vm, request).await.unwrap();
    channel.send_input(b"echo hi\r").await.unwrap();
    assert_eq!(
        channel.next().await.unwrap(),
        Some(ShellEvent::Output(b"echo hi\r".to_vec()))
    );
    channel.resize(30, 100).unwrap();
    assert_eq!(
        channel.next().await.unwrap(),
        Some(ShellEvent::Exit {
            code: Some(3),
            signal: None
        })
    );
}

#[tokio::test]
async fn cli_shell_relays_over_unix_socket_and_tcp() {
    let fixture = fixture().await;
    let unix = Client::new(
        "http://localhost",
        Some(&fixture.socket),
        Some(fixture.api.clone()),
    );
    let request = ShellAttachRequest {
        command: Some(vec!["id".into(), "-u".into()]),
        user: Some("nobody".into()),
        rows: Some(40),
        cols: Some(120),
        ..Default::default()
    };
    exercise(&unix.unwrap(), &fixture.vm, &request).await;
    let tcp = Client::new(&fixture.base, None, Some(fixture.api.clone())).unwrap();
    exercise(&tcp, &fixture.vm, &ShellAttachRequest::default()).await;
    let resize = ClientMessage::Resize {
        rows: 30,
        cols: 100,
    };
    assert_eq!(
        *fixture.frames.lock().unwrap(),
        [
            ClientMessage::Attach {
                version: 2,
                session: None,
                command: vec!["id".into(), "-u".into()],
                user: Some("nobody".into()),
                cwd: None,
                rows: 40,
                cols: 120,
            },
            resize.clone(),
            ClientMessage::Open {
                version: 1,
                command: vec!["/bin/sh".into(), "-i".into()],
                rows: 24,
                cols: 80,
            },
            resize,
        ]
    );
    let actions: Vec<_> = firemage_queries::activity(&fixture.db, None)
        .await
        .unwrap()
        .into_iter()
        .filter(|row| row.action == "vm.shell" && row.resource == fixture.vm)
        .collect();
    assert_eq!(actions.len(), 2);
    let legacy = ShellAttachRequest {
        user: Some("legacy".into()),
        ..Default::default()
    };
    let error = tcp.shell_channel(&fixture.vm, &legacy).await.err().unwrap();
    assert!(error.to_string().contains("restart the VM"), "{error}");
}

#[tokio::test]
async fn tickets_only_redeem_over_the_transport_that_minted_them() {
    let fixture = fixture().await;
    let http = reqwest::Client::new();
    let sessions = format!("{}/v1/vms/{}/shell/sessions", fixture.base, fixture.vm);
    let bearer = format!("Bearer {}", fixture.api);
    let cookie = format!("__Host-firemage_session={}", fixture.session);
    let csrf = firemage_auth::token_hash(&format!("firemage-browser-csrf:{}", fixture.session));
    let mint = |browser: bool| {
        let request = http.post(&sessions).json(&serde_json::json!({}));
        let request = if browser {
            request
                .header("cookie", &cookie)
                .header("origin", ORIGIN)
                .header("x-csrf-token", &csrf)
        } else {
            request.header("authorization", &bearer)
        };
        async move {
            let session: firemage_wire::WebShellSession =
                request.send().await.unwrap().json().await.unwrap();
            session.ticket
        }
    };
    let upgrade = |ticket: String, browser: bool| {
        let request = http
            .get(format!("{}/v1/vms/{}/shell/ws", fixture.base, fixture.vm))
            .header("connection", "Upgrade")
            .header("upgrade", "websocket")
            .header("sec-websocket-version", "13")
            .header("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==")
            .header(
                "sec-websocket-protocol",
                format!("firemage-shell, {ticket}"),
            );
        let request = if browser {
            request.header("cookie", &cookie).header("origin", ORIGIN)
        } else {
            request.header("authorization", &bearer)
        };
        async move { request.send().await.unwrap().status() }
    };
    let forbidden = reqwest::StatusCode::FORBIDDEN;
    assert_eq!(upgrade(mint(false).await, true).await, forbidden);
    assert_eq!(upgrade(mint(true).await, false).await, forbidden);
    let ticket = mint(false).await;
    let upgraded = reqwest::StatusCode::SWITCHING_PROTOCOLS;
    assert_eq!(upgrade(ticket.clone(), false).await, upgraded);
    assert_eq!(upgrade(ticket, false).await, forbidden);
}

#[tokio::test]
async fn browser_session_lists_allow_missing_origin_and_reject_foreign_origin() {
    let fixture = fixture().await;
    let http = reqwest::Client::new();
    let sessions = format!("{}/v1/vms/{}/shell/sessions", fixture.base, fixture.vm);
    let cookie = format!("__Host-firemage_session={}", fixture.session);
    for origin in [None, Some(ORIGIN), Some("https://foreign.example.test")] {
        let mut request = http.get(&sessions).header("cookie", &cookie);
        if let Some(origin) = origin {
            request = request.header("origin", origin);
        }
        let response = request.send().await.unwrap();
        if origin.is_some_and(|origin| origin != ORIGIN) {
            assert_eq!(response.status(), reqwest::StatusCode::FORBIDDEN);
        } else {
            assert_eq!(response.status(), reqwest::StatusCode::OK);
            assert_eq!(
                response
                    .json::<Vec<firemage_wire::ShellSession>>()
                    .await
                    .unwrap(),
                [session_entry()]
            );
        }
    }
    let denied = http.get(&sessions).send().await.unwrap();
    assert_eq!(denied.status(), reqwest::StatusCode::UNAUTHORIZED);
    let kill = http
        .delete(format!("{sessions}/work"))
        .header("cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(kill.status(), reqwest::StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn named_sessions_list_kill_and_detach_through_the_server() {
    let fixture = fixture().await;
    let client = Client::new(&fixture.base, None, Some(fixture.api.clone())).unwrap();
    assert_eq!(
        client.shell_sessions(&fixture.vm).await.unwrap(),
        [session_entry()]
    );
    client
        .kill_shell_session(&fixture.vm, "work")
        .await
        .unwrap();
    let error = client
        .kill_shell_session(&fixture.vm, "ghost")
        .await
        .unwrap_err();
    assert!(error.to_string().contains("404"), "{error}");
    let request = ShellAttachRequest {
        session: Some("work".into()),
        ..Default::default()
    };
    let mut channel = client.shell_channel(&fixture.vm, &request).await.unwrap();
    assert!(!channel.is_created());
    channel.detach().await.unwrap();
    assert_eq!(
        channel.next().await.unwrap(),
        Some(ShellEvent::Detached(
            firemage_client::DetachReason::Requested
        ))
    );
    let activity = firemage_queries::activity(&fixture.db, None).await.unwrap();
    let resources = |action: &str| {
        activity
            .iter()
            .filter(|row| row.action == action)
            .map(|row| row.resource.clone())
            .collect::<Vec<_>>()
    };
    // Named attaches and kills both record the session name.
    let named = [format!("{}/work", fixture.vm)];
    assert_eq!(resources("vm.shell.kill"), named);
    assert_eq!(resources("vm.shell"), named);
}

// Input sent after the guest exited must not reset the connection before the client reads
// the exit: the relay drains client frames while it closes.
#[tokio::test]
async fn input_after_the_exit_still_reads_the_exit() {
    let fixture = fixture().await;
    let tcp = Client::new(&fixture.base, None, Some(fixture.api.clone())).unwrap();
    let request = ShellAttachRequest::default();
    let mut channel = tcp.shell_channel(&fixture.vm, &request).await.unwrap();
    channel.resize(30, 100).unwrap();
    for _ in 0..20 {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        channel.send_input(b"x").await.unwrap();
    }
    assert_eq!(
        channel.next().await.unwrap(),
        Some(ShellEvent::Exit {
            code: Some(3),
            signal: None
        })
    );
}

// CORE-044: a 1 MiB paste into a program that echoes it back, after reading nothing for 6 s,
// arrives whole, and output keeps flowing while the paste waits.
#[tokio::test]
async fn a_paste_waits_for_a_slow_echo_while_output_flows() {
    let fixture = fixture().await;
    let client = Client::new(&fixture.base, None, Some(fixture.api.clone())).unwrap();
    let request = ShellAttachRequest {
        user: Some("slow".into()),
        ..Default::default()
    };
    let mut channel = client.shell_channel(&fixture.vm, &request).await.unwrap();
    let input = channel.input();
    let paste = tokio::spawn(async move {
        for chunk in vec![b'p'; 1 << 20].chunks(16_384) {
            input.send(chunk).await?;
        }
        anyhow::Ok(())
    });
    let (mut ticks, mut echoed) = (0, 0);
    while echoed < 1 << 20 {
        let event = tokio::time::timeout(std::time::Duration::from_secs(30), channel.next());
        match event.await.unwrap().unwrap() {
            Some(ShellEvent::Output(bytes)) if bytes == b"tick" => ticks += 1,
            Some(ShellEvent::Output(bytes)) => {
                assert!(bytes.iter().all(|&byte| byte == b'p'));
                echoed += bytes.len();
                tokio::time::sleep(std::time::Duration::from_millis(1)).await;
            }
            event => panic!("unexpected {event:?} after {echoed} echoed bytes"),
        }
    }
    assert_eq!((ticks, echoed), (TICKS, 1 << 20));
    paste.await.unwrap().unwrap();
}

// S1: a guest that exits while a paste is still being written reports its exit, not the
// failed write.
#[tokio::test]
async fn an_exit_during_a_paste_wins_over_the_failed_write() {
    let fixture = fixture().await;
    let client = Client::new(&fixture.base, None, Some(fixture.api.clone())).unwrap();
    let request = ShellAttachRequest {
        user: Some("abrupt".into()),
        ..Default::default()
    };
    for _ in 0..3 {
        let mut channel = client.shell_channel(&fixture.vm, &request).await.unwrap();
        let input = channel.input();
        let paste = tokio::spawn(async move { while input.send(&[b'p'; 16_384]).await.is_ok() {} });
        let event = tokio::time::timeout(std::time::Duration::from_secs(10), channel.next());
        let exit = ShellEvent::Exit {
            code: Some(7),
            signal: None,
        };
        assert_eq!(event.await.unwrap().unwrap(), Some(exit));
        paste.abort();
    }
}

// `main` needs `workload.tty` (409 without), takes no session (400), and always reaches the
// guest as `Attach { session: "main" }`, never as an `Open` that would start a root shell.
#[tokio::test]
async fn main_attaches_only_with_workload_tty_and_never_opens_a_shell() {
    let main = ShellAttachRequest {
        main: true,
        ..Default::default()
    };
    let plain = fixture().await;
    let client = Client::new(&plain.base, None, Some(plain.api.clone())).unwrap();
    let error = client.shell_channel(&plain.vm, &main).await.err().unwrap();
    let text = error.to_string();
    assert!(text.contains("409") && text.contains("vm logs"), "{text}");
    let status = reqwest::Client::new()
        .post(format!("{}/v1/vms/{}/shell/sessions", plain.base, plain.vm))
        .header("authorization", format!("Bearer {}", plain.api))
        .json(&serde_json::json!({"main": true, "session": "work"}))
        .send()
        .await
        .unwrap()
        .status();
    assert_eq!(status, reqwest::StatusCode::BAD_REQUEST);

    let fixture = fixture_with(serde_json::json!({"workload": {"tty": true}})).await;
    let client = Client::new(&fixture.base, None, Some(fixture.api.clone())).unwrap();
    let mut channel = client.shell_channel(&fixture.vm, &main).await.unwrap();
    assert!(!channel.is_created());
    channel.detach().await.unwrap();
    assert_eq!(
        channel.next().await.unwrap(),
        Some(ShellEvent::Detached(
            firemage_client::DetachReason::Requested
        ))
    );
    assert_eq!(
        fixture.frames.lock().unwrap()[0],
        ClientMessage::Attach {
            version: 2,
            session: Some("main".into()),
            command: vec!["/bin/sh".into(), "-i".into()],
            user: None,
            cwd: None,
            rows: 24,
            cols: 80,
        }
    );
    let activity = firemage_queries::activity(&fixture.db, None).await.unwrap();
    let shells: Vec<_> = activity
        .iter()
        .filter(|row| row.action == "vm.shell")
        .map(|row| row.resource.clone())
        .collect();
    assert_eq!(shells, [format!("{}/main", fixture.vm)]);
}

// A refresh by another CLI command rotates the session's hash; the open shell keeps going,
// and only revocation ends it.
#[tokio::test]
async fn shell_survives_a_session_refresh_but_not_revocation() {
    let fixture = fixture().await;
    let client = Client::new(&fixture.base, None, Some(fixture.session.clone())).unwrap();
    let request = ShellAttachRequest::default();
    let mut channel = client.shell_channel(&fixture.vm, &request).await.unwrap();
    let old = firemage_auth::token_hash(&fixture.session);
    let fresh = firemage_auth::token_hash(&firemage_auth::new_token("session"));
    let expires = firemage_queries::now() + 3600;
    firemage_queries::rotate(&fixture.db, &old, fresh.clone(), expires)
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(2500)).await;
    channel.send_input(b"still here").await.unwrap();
    assert_eq!(
        channel.next().await.unwrap(),
        Some(ShellEvent::Output(b"still here".to_vec()))
    );
    let (user, credential) = firemage_queries::authenticate(&fixture.db, &fresh)
        .await
        .unwrap()
        .unwrap();
    let deleted = firemage_queries::delete_token(&fixture.db, &user.id, &credential.id);
    assert!(deleted.await.unwrap());
    let ended = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            match channel.next().await {
                Ok(Some(ShellEvent::Output(_))) => continue,
                other => break other,
            }
        }
    })
    .await
    .expect("revocation did not end the shell");
    assert!(
        !matches!(ended, Ok(Some(ShellEvent::Exit { .. }))),
        "{ended:?}"
    );
}
