use super::*;
use firemage_guest_protocol::{SessionState, read_frame};
use firemage_wire::VmSpec;

fn entry(name: &str) -> SessionInfo {
    SessionInfo {
        name: name.into(),
        state: SessionState::Running,
        attached: false,
        rows: 24,
        cols: 80,
        started: 1,
        program: "/bin/sh".into(),
        user: None,
        exit: None,
    }
}

// A running VM whose guest socket answers each connection with the next reply.
async fn runtime(replies: Vec<ServerMessage>) -> (Runtime, String, String, tempfile::TempDir) {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap();
    let spec: VmSpec = serde_json::from_value(serde_json::json!({
        "name":"shell", "security":{"mode":"trusted"}, "web_terminal":{"max_sessions":2}
    }))
    .unwrap();
    let json = serde_json::to_string(&spec).unwrap();
    let row = firemage_queries::insert_vm(&db, &owner.id, "shell", json, "/unused.sock".into())
        .await
        .unwrap();
    let pid = std::process::id() as i32;
    let identity = firemage_runtime_process::identity(pid).unwrap();
    firemage_queries::set_process(&db, &row.id, pid, identity)
        .await
        .unwrap();
    let row = firemage_queries::vm(&db, &owner.id, &row.id).await.unwrap();
    let row = firemage_queries::set_vm_state(&db, row, "running", None, Some(pid))
        .await
        .unwrap();
    let config = firemage_config::Server {
        data_dir: Some(directory.path().into()),
        ..Default::default()
    };
    let runtime = Runtime::new(db, config);
    runtime.prepare_shell_directory(&row, &spec).await.unwrap();
    let listener = tokio::net::UnixListener::bind(runtime.shell_socket(&row, &spec)).unwrap();
    tokio::spawn(async move {
        for reply in replies {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = [0; 13];
            stream.read_exact(&mut request).await.unwrap();
            stream.write_all(b"OK 1234\n").await.unwrap();
            let length = stream.read_u32().await.unwrap();
            let mut frame = length.to_be_bytes().to_vec();
            frame.resize(4 + length as usize, 0);
            stream.read_exact(&mut frame[4..]).await.unwrap();
            let _: ClientMessage = read_frame(&mut frame.as_slice()).unwrap();
            let mut bytes = Vec::new();
            firemage_guest_protocol::write_frame(&mut bytes, &reply).unwrap();
            stream.write_all(&bytes).await.unwrap();
        }
    });
    (runtime, owner.id, row.id, directory)
}

fn kind(error: anyhow::Error) -> String {
    match error.downcast::<ShellSessionError>().unwrap() {
        ShellSessionError::NotFound => "not-found".into(),
        ShellSessionError::OldGuest => "old".into(),
        ShellSessionError::Unavailable(_) => "unavailable".into(),
        ShellSessionError::Refused(message) => message,
    }
}

#[tokio::test]
async fn list_and_kill_map_guest_replies() {
    let sessions = |names: &[&str]| ServerMessage::Sessions {
        sessions: names.iter().map(|name| entry(name)).collect(),
    };
    let error = |message: &str| ServerMessage::Error {
        message: message.into(),
    };
    let (runtime, owner, id, _directory) = runtime(vec![
        sessions(&["a", "b"]),
        ServerMessage::Killed,
        error(NO_SUCH_SESSION),
        error("unknown variant `list`, expected one of `open`"),
        error("session is starting; try again"),
        ServerMessage::Killed,
    ])
    .await;
    let listed = runtime.shell_sessions(&owner, &id).await.unwrap();
    assert_eq!(listed.len(), 2);
    runtime.kill_shell_session(&owner, &id, "a").await.unwrap();
    let kill = |name: &'static str| runtime.kill_shell_session(&owner, &id, name);
    assert_eq!(kind(kill("a").await.unwrap_err()), "not-found");
    assert_eq!(
        kind(runtime.shell_sessions(&owner, &id).await.unwrap_err()),
        "old"
    );
    assert_eq!(
        kind(kill("a").await.unwrap_err()),
        "session is starting; try again"
    );
    // A kill must be answered with `Killed`, never with a listing.
    assert!(runtime.shell_sessions(&owner, &id).await.is_err());
    assert!(
        runtime
            .kill_shell_session(&owner, &id, "../x")
            .await
            .is_err()
    );
    assert!(runtime.shell_sessions("stranger", &id).await.is_err());
}

// S8: one bad entry, a duplicate, or more entries than the protocol allows refuses the reply.
#[test]
fn hostile_session_lists_are_refused() {
    let names = |count: usize| {
        (0..count)
            .map(|i| entry(&format!("s{i}")))
            .collect::<Vec<_>>()
    };
    // A helper that booted with a larger limit than the current spec still lists fine.
    ensure_session_list(&names(MAX_SESSIONS as usize + 1)).unwrap();
    let mut long = entry("x");
    long.program = "p".repeat(257);
    let mut escape = entry("y");
    escape.program = "\x1b]0;title\x07".into();
    for sessions in [
        names(MAX_SESSIONS as usize + 2),
        vec![entry("a"), entry("a")],
        vec![entry("../etc")],
        vec![long],
        vec![escape],
    ] {
        assert!(ensure_session_list(&sessions).is_err(), "{sessions:?}");
    }
}
