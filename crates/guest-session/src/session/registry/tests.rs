#![allow(unsafe_code)]
use super::{Attachment, replay::Cursor, ring::Ring};
use crate::session::{Limits, Registry};
use firemage_guest_protocol::{
    ClientMessage, DetachReason, SESSION_VERSION, ServerMessage, SessionInfo, SessionState,
    TerminalModes, decode_data, encode_data, read_frame, write_frame,
};
use std::{
    fs::File,
    io::{self, Read, Write},
    os::{fd::OwnedFd, unix::net::UnixStream},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

fn registry(adjust: impl FnOnce(&mut Limits)) -> Arc<Registry> {
    let mut limits = Limits::default();
    adjust(&mut limits);
    Registry::new(limits)
}

// Sends `message` as the first frame of a new connection served on its own thread.
fn connect(
    registry: &Arc<Registry>,
    message: &ClientMessage,
) -> (UnixStream, thread::JoinHandle<io::Result<()>>) {
    let (mut host, guest) = UnixStream::pair().unwrap();
    host.set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let registry = registry.clone();
    let guest = File::from(OwnedFd::from(guest));
    let permit = crate::listener::Permit::unlimited();
    let handle = thread::spawn(move || super::super::service::serve(&registry, guest, permit));
    write_frame(&mut host, message).unwrap();
    (host, handle)
}

fn attach_message(name: &str, command: &str, size: (u16, u16)) -> ClientMessage {
    ClientMessage::Attach {
        version: SESSION_VERSION,
        session: Some(name.into()),
        command: vec!["/bin/sh".into(), "-c".into(), command.into()],
        user: None,
        cwd: None,
        rows: size.0,
        cols: size.1,
    }
}

// Attaches (creating when absent) and checks the greeting.
fn attach(registry: &Arc<Registry>, name: &str, command: &str, created: bool) -> UnixStream {
    let (mut host, _) = connect(registry, &attach_message(name, command, (24, 80)));
    let greeting = read_frame::<_, ServerMessage>(&mut host).unwrap();
    let expected = ServerMessage::Attached {
        session: Some(name.into()),
        created,
    };
    assert_eq!(greeting, expected);
    host
}

// Output until `needle` appears; any other frame fails the test.
fn read_until(host: &mut UnixStream, needle: &str) -> String {
    let mut output = String::new();
    while !output.contains(needle) {
        match read_frame::<_, ServerMessage>(host).unwrap() {
            ServerMessage::Output { data } => {
                output.push_str(&String::from_utf8_lossy(&decode_data(&data).unwrap()))
            }
            message => panic!("unexpected {message:?} before {needle:?}: {output:?}"),
        }
    }
    output
}

fn next_non_output(host: &mut UnixStream) -> ServerMessage {
    loop {
        match read_frame::<_, ServerMessage>(host).unwrap() {
            ServerMessage::Output { .. } => {}
            message => return message,
        }
    }
}

fn send(host: &mut UnixStream, message: &ClientMessage) {
    write_frame(host, message).unwrap();
}

fn input(host: &mut UnixStream, text: &str) {
    let data = encode_data(text.as_bytes());
    send(host, &ClientMessage::Input { data });
}

fn request(registry: &Arc<Registry>, message: &ClientMessage) -> ServerMessage {
    let (mut host, handle) = connect(registry, message);
    let reply = read_frame::<_, ServerMessage>(&mut host).unwrap();
    let _ = handle.join().unwrap();
    reply
}

fn list(registry: &Arc<Registry>) -> Vec<SessionInfo> {
    let list = ClientMessage::List {
        version: SESSION_VERSION,
    };
    let ServerMessage::Sessions { sessions } = request(registry, &list) else {
        panic!("expected sessions");
    };
    sessions
}

fn kill(registry: &Arc<Registry>, name: &str) -> ServerMessage {
    let kill = ClientMessage::Kill {
        version: SESSION_VERSION,
        session: name.into(),
    };
    request(registry, &kill)
}

fn wait_for(what: &str, mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !condition() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(20));
    }
}

fn is_alive(pid: i32) -> bool {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
    stat.rsplit_once(')')
        .is_some_and(|(_, fields)| fields.split_whitespace().next() != Some("Z"))
}

#[test]
fn ring_keeps_the_newest_bytes_by_absolute_offset() {
    let mut ring = Ring::new(8);
    ring.push(b"abc\ndef");
    ring.push(b"ghij");
    assert_eq!((ring.start(), ring.end()), (3, 11));
    assert!(ring.read(2, 8).is_none());
    let mut bytes = Vec::new();
    let mut offset = 3;
    while let Some(chunk) = ring.read(offset, 3).filter(|chunk| !chunk.is_empty()) {
        bytes.extend_from_slice(chunk);
        offset += chunk.len() as u64;
    }
    assert_eq!(bytes, b"\ndefghij");
    assert_eq!(ring.line_start(3), 4);
    assert_eq!(ring.line_start(5), 11);
    ring.push(&[b'x'; 20]);
    assert_eq!((ring.start(), ring.end()), (23, 31));
    // Storage never grows past the budget, and a tombstone keeps only its scrollback.
    let mut ring = Ring::new(1100 * 1024);
    for _ in 0..300 {
        ring.push(&[b'y'; 8192]);
    }
    assert_eq!(ring.allocated(), 1100 * 1024);
    ring.trim(0);
    assert_eq!(
        (ring.allocated(), ring.start(), ring.end()),
        (0, 300 * 8192, 300 * 8192)
    );
}

fn replayed(ring: &Ring, modes: &TerminalModes, scrollback: usize, running: bool) -> String {
    let mut cursor = Cursor::replay(ring, modes, scrollback, running);
    let mut bytes = Vec::new();
    while let Some(chunk) = cursor.next(ring, 4).unwrap() {
        bytes.extend_from_slice(&chunk);
    }
    assert!(cursor.is_caught_up(ring));
    String::from_utf8(bytes).unwrap()
}

#[test]
fn replay_starts_on_a_line_and_stops_where_the_alternate_screen_began() {
    let mut ring = Ring::new(1024);
    let mut modes = TerminalModes::default();
    let push = |ring: &mut Ring, modes: &mut TerminalModes, bytes: &[u8]| {
        modes.scan(ring.end(), bytes);
        ring.push(bytes);
    };
    push(
        &mut ring,
        &mut modes,
        b"\x1b[31mtrimmed\nline one\n$ vim\n\x1b[?2004h",
    );
    let primary = replayed(&ring, &modes, 1024, true);
    assert_eq!(
        primary,
        "\x1b[31mtrimmed\nline one\n$ vim\n\x1b[?2004h\x1b[?2004h"
    );
    // A trimmed window starts after its first newline, never mid-sequence.
    assert_eq!(replayed(&ring, &modes, 20, false), "$ vim\n\x1b[?2004h");
    push(&mut ring, &mut modes, b"\x1b[?1049h\x1b[?1000hTUI FRAME");
    let alternate = replayed(&ring, &modes, 1024, true);
    assert_eq!(
        alternate,
        "\x1b[31mtrimmed\nline one\n$ vim\n\x1b[?2004h\x1b[?1049h\x1b[H\x1b[2J\x1b[?1000h\x1b[?2004h"
    );
    // A frame older than the whole window leaves only the fresh alternate screen.
    assert_eq!(
        replayed(&ring, &modes, 9, true),
        "\x1b[?1049h\x1b[H\x1b[2J\x1b[?1000h\x1b[?2004h"
    );
}

// B1: the process belongs to the owner thread, so it survives the thread that created it.
#[test]
fn named_session_survives_its_creating_connection_and_replays_on_reattach() {
    let registry = registry(|_| {});
    let command = "echo pid=$$; read line; echo got=$line; sleep 60";
    let creator = {
        let registry = registry.clone();
        thread::spawn(move || {
            let mut host = attach(&registry, "work", command, true);
            let output = read_until(&mut host, "\n");
            send(&mut host, &ClientMessage::Close);
            output
        })
    };
    let output = creator.join().unwrap();
    let pid: i32 = output
        .split("pid=")
        .nth(1)
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|pid| pid.parse().ok())
        .unwrap();
    wait_for("detach", || {
        list(&registry).first().is_some_and(|s| !s.attached)
    });
    assert!(is_alive(pid), "session died with its creating thread");
    let mut host = attach(&registry, "work", "ignored", false);
    let replay = read_until(&mut host, "pid=");
    assert!(replay.contains(&format!("pid={pid}")), "{replay}");
    input(&mut host, "hello\n");
    read_until(&mut host, "got=hello");
    let [session] = &list(&registry)[..] else {
        panic!("expected one session");
    };
    assert_eq!(
        (session.state, session.attached),
        (SessionState::Running, true)
    );
    assert_eq!(session.program, "/bin/sh");
    assert_eq!(kill(&registry, "work"), ServerMessage::Killed);
    assert!(matches!(
        next_non_output(&mut host),
        ServerMessage::Exit { .. }
    ));
    wait_for("removal after kill", || list(&registry).is_empty());
    wait_for("reaped leader", || !is_alive(pid));
}

// S3: the newest attach wins, and each connection sees `Attached` before `Detached`.
#[test]
fn takeover_detaches_the_previous_attacher() {
    let registry = registry(|_| {});
    let mut first = attach(&registry, "shared", "echo ready; sleep 60", true);
    read_until(&mut first, "ready");
    let mut second = attach(&registry, "shared", "ignored", false);
    assert_eq!(
        next_non_output(&mut first),
        ServerMessage::Detached {
            reason: DetachReason::TakenOver
        }
    );
    read_until(&mut second, "ready");
    send(&mut second, &ClientMessage::Detach);
    assert_eq!(
        next_non_output(&mut second),
        ServerMessage::Detached {
            reason: DetachReason::Requested
        }
    );
    assert_eq!(kill(&registry, "shared"), ServerMessage::Killed);
}

// S2: two attaches in one wake; the first still reads `Attached` before `Detached`.
#[test]
fn same_wake_takeover_greets_before_detaching() {
    let registry = registry(|_| {});
    let mut owner = attach(&registry, "race", "echo ready; sleep 60", true);
    read_until(&mut owner, "ready");
    let session = registry.running("race").unwrap();
    let greeting = ServerMessage::Attached {
        session: Some("race".into()),
        created: false,
    };
    let mut hosts = Vec::new();
    {
        let mut shared = session.shared();
        for _ in 0..2 {
            let (host, guest) = UnixStream::pair().unwrap();
            host.set_read_timeout(Some(Duration::from_secs(10)))
                .unwrap();
            let guest = File::from(OwnedFd::from(guest));
            let mut attachment = Attachment::new(guest, Vec::new()).unwrap();
            attachment.greeting = greeting.clone();
            shared.pending.push(attachment);
            hosts.push(host);
        }
    }
    session.wake();
    let taken = ServerMessage::Detached {
        reason: DetachReason::TakenOver,
    };
    let [mut first, mut second] = <[UnixStream; 2]>::try_from(hosts).unwrap();
    assert_eq!(
        read_frame::<_, ServerMessage>(&mut first).unwrap(),
        greeting
    );
    assert_eq!(next_non_output(&mut first), taken);
    assert_eq!(
        read_frame::<_, ServerMessage>(&mut second).unwrap(),
        greeting
    );
    read_until(&mut second, "ready");
    assert_eq!(next_non_output(&mut owner), taken);
    assert_eq!(kill(&registry, "race"), ServerMessage::Killed);
}

// N8: input that arrived with the opening frame is applied without waiting for more.
#[test]
fn input_sent_with_the_attach_is_applied() {
    let registry = registry(|_| {});
    let command = "echo ready; read line; echo got=$line; sleep 60";
    let mut first = attach(&registry, "eager", command, true);
    read_until(&mut first, "ready");
    let (mut host, guest) = UnixStream::pair().unwrap();
    host.set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let mut bytes = Vec::new();
    write_frame(&mut bytes, &attach_message("eager", "", (24, 80))).unwrap();
    let data = encode_data(b"hi\n");
    write_frame(&mut bytes, &ClientMessage::Input { data }).unwrap();
    host.write_all(&bytes).unwrap();
    let registry_ = registry.clone();
    let guest = File::from(OwnedFd::from(guest));
    let permit = crate::listener::Permit::unlimited();
    thread::spawn(move || super::super::service::serve(&registry_, guest, permit));
    assert!(matches!(
        read_frame::<_, ServerMessage>(&mut host).unwrap(),
        ServerMessage::Attached { created: false, .. }
    ));
    read_until(&mut host, "got=hi");
    assert_eq!(kill(&registry, "eager"), ServerMessage::Killed);
}

// S1: a slow but steady reader holds the program back instead of losing output.
#[test]
fn slow_reader_pauses_the_program_and_receives_every_byte() {
    let registry = registry(|_| {});
    let command = "head -c 2097152 /dev/zero | tr '\\0' x; echo; echo done";
    let mut host = attach(&registry, "flood", command, true);
    let mut received = 0;
    loop {
        thread::sleep(Duration::from_millis(2));
        let ServerMessage::Output { data } = read_frame::<_, ServerMessage>(&mut host).unwrap()
        else {
            panic!("output was interrupted after {received} bytes");
        };
        let chunk = decode_data(&data).unwrap();
        received += chunk.iter().filter(|&&byte| byte == b'x').count();
        if String::from_utf8_lossy(&chunk).contains("done") {
            break;
        }
    }
    assert_eq!(received, 2 << 20);
}

// CORE-044: input faster than the program reads it pauses the sender instead of failing.
#[test]
fn large_input_waits_for_a_slow_reader() {
    let registry = registry(|_| {});
    let command = "stty raw -echo; echo ready; for i in $(seq 64); do \
        dd bs=16384 count=1 iflag=fullblock of=/dev/null 2>/dev/null; sleep 0.02; done; echo done";
    let mut host = attach(&registry, "paste", command, true);
    read_until(&mut host, "ready");
    let data = encode_data(&[b'a'; 16384]);
    for _ in 0..64 {
        send(&mut host, &ClientMessage::Input { data: data.clone() });
    }
    read_until(&mut host, "done");
    assert!(matches!(
        next_non_output(&mut host),
        ServerMessage::Exit { code: Some(0), .. }
    ));
}

// The attach applies the attacher's size, and SIGWINCH is forced even when it is unchanged.
#[test]
fn reattach_resizes_and_forces_a_redraw() {
    let registry = registry(|_| {});
    let command = "trap 'echo W; stty size' WINCH; echo ready; while :; do sleep 0.1; done";
    // A session per case: bash drops a trapped signal that arrives while that trap still runs.
    for (name, size, needle) in [("same", (24, 80), "W"), ("resized", (37, 91), "37 91")] {
        let mut host = attach(&registry, name, command, true);
        read_until(&mut host, "ready");
        send(&mut host, &ClientMessage::Close);
        wait_for("detach", || {
            list(&registry)
                .iter()
                .any(|s| s.name == name && !s.attached)
        });
        let (mut host, _) = connect(&registry, &attach_message(name, "", size));
        assert!(matches!(
            read_frame::<_, ServerMessage>(&mut host).unwrap(),
            ServerMessage::Attached { created: false, .. }
        ));
        read_until(&mut host, needle);
        assert_eq!(kill(&registry, name), ServerMessage::Killed);
    }
}

#[test]
fn limit_refuses_running_sessions_and_evicts_the_oldest_tombstone() {
    let registry = registry(|limits| limits.max_sessions = 2);
    let mut long = attach(&registry, "long", "echo up; sleep 60", true);
    read_until(&mut long, "up");
    let mut short = attach(&registry, "short", "sleep 0.3", true);
    send(&mut short, &ClientMessage::Close);
    wait_for("tombstone", || {
        list(&registry)
            .iter()
            .any(|s| s.name == "short" && s.state == SessionState::Exited)
    });
    let exited = list(&registry)
        .into_iter()
        .find(|s| s.name == "short")
        .unwrap();
    assert_eq!(exited.exit.unwrap().code, Some(0));
    // The tombstone makes room; a third running session does not.
    let mut third = attach(&registry, "third", "echo three; sleep 60", true);
    read_until(&mut third, "three");
    let (mut refused, handle) = connect(&registry, &attach_message("fourth", "true", (24, 80)));
    let ServerMessage::Error { message } = read_frame::<_, ServerMessage>(&mut refused).unwrap()
    else {
        panic!("expected the limit error");
    };
    assert!(message.contains("vm session kill"), "{message}");
    assert!(handle.join().unwrap().is_err());
    let names: Vec<_> = list(&registry).into_iter().map(|s| s.name).collect();
    assert_eq!(names, ["long", "third"]);
    for name in ["long", "third"] {
        assert_eq!(kill(&registry, name), ServerMessage::Killed);
    }
}

// A detached exit leaves a tombstone: attach replays it and gets `Exit`, which removes it.
#[test]
fn tombstone_replays_then_reports_the_exit() {
    let registry = registry(|_| {});
    let mut host = attach(&registry, "job", "read x; echo finished; exit 4", true);
    send(&mut host, &ClientMessage::Close);
    drop(host);
    wait_for("detach", || {
        list(&registry).first().is_some_and(|s| !s.attached)
    });
    let mut host = attach(&registry, "job", "", false);
    input(&mut host, "go\n");
    read_until(&mut host, "finished");
    assert!(matches!(
        next_non_output(&mut host),
        ServerMessage::Exit { code: Some(4), .. }
    ));
    // The owner retires the entry right after sending `Exit`.
    wait_for("an attached exit removes the entry", || {
        list(&registry).is_empty()
    });
    // Each program exits only once the test has detached, however slow the host is.
    let directory = tempfile::tempdir().unwrap();
    let go = directory.path().join("go");
    let after_go = |rest: &str| {
        let go = go.display();
        format!("while [ ! -e {go} ]; do sleep 0.02; done; {rest}")
    };
    let mut host = attach(&registry, "late", &after_go("echo early; exit 5"), true);
    send(&mut host, &ClientMessage::Detach);
    assert!(matches!(
        next_non_output(&mut host),
        ServerMessage::Detached { .. }
    ));
    std::fs::write(&go, "").unwrap();
    wait_for("tombstone", || {
        list(&registry).first().is_some_and(|s| s.exit.is_some())
    });
    let mut host = attach(&registry, "late", "", false);
    read_until(&mut host, "early");
    assert_eq!(
        next_non_output(&mut host),
        ServerMessage::Exit {
            code: Some(5),
            signal: None
        }
    );
    wait_for("removal after replay", || list(&registry).is_empty());
    // Killing a tombstone removes it without an attach.
    std::fs::remove_file(&go).unwrap();
    let mut host = attach(&registry, "gone", &after_go("exit 0"), true);
    send(&mut host, &ClientMessage::Close);
    wait_for("detach", || {
        list(&registry).first().is_some_and(|s| !s.attached)
    });
    std::fs::write(&go, "").unwrap();
    wait_for("tombstone", || {
        list(&registry).first().is_some_and(|s| s.exit.is_some())
    });
    assert_eq!(kill(&registry, "gone"), ServerMessage::Killed);
    assert!(list(&registry).is_empty());
    let ServerMessage::Error { message } = kill(&registry, "gone") else {
        panic!("expected an error");
    };
    assert_eq!(message, firemage_guest_protocol::NO_SUCH_SESSION);
}

// S6: kill hangs up first, so a leader that handles SIGHUP gets to run its handler.
#[test]
fn kill_hangs_up_before_the_sweep_and_leaves_no_zombie() {
    let registry = registry(|limits| limits.kill_grace = Duration::from_secs(30));
    let marker = tempfile::NamedTempFile::new().unwrap();
    let path = marker.path().display().to_string();
    let command =
        format!("trap 'echo hup > {path}; exit 0' HUP; echo pid=$$; while :; do sleep 0.1; done");
    let mut host = attach(&registry, "agent", &command, true);
    let output = read_until(&mut host, "\n");
    let pid: i32 = output.trim().trim_start_matches("pid=").parse().unwrap();
    send(&mut host, &ClientMessage::Close);
    let started = Instant::now();
    assert_eq!(kill(&registry, "agent"), ServerMessage::Killed);
    wait_for("removal", || list(&registry).is_empty());
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "waited for the sweep"
    );
    assert_eq!(std::fs::read_to_string(marker.path()).unwrap(), "hup\n");
    wait_for("reaped leader", || !is_alive(pid));
}

#[test]
fn detached_timeout_ends_an_idle_session() {
    let registry = registry(|limits| {
        limits.detached_timeout = Some(Duration::from_millis(300));
        limits.kill_grace = Duration::from_millis(200);
    });
    let mut host = attach(&registry, "idle", "trap '' HUP; echo up; sleep 60", true);
    read_until(&mut host, "up");
    send(&mut host, &ClientMessage::Close);
    wait_for("timeout tombstone", || {
        list(&registry)
            .first()
            .is_some_and(|s| s.state == SessionState::Exited)
    });
}

// S4: a session's shell inherits none of the helper's other descriptors.
#[test]
fn sessions_inherit_only_their_terminal() {
    let registry = registry(|_| {});
    let mut first = attach(&registry, "one", "echo up; sleep 60", true);
    read_until(&mut first, "up");
    let command = "echo begin; ls -l /proc/$$/fd; echo end";
    let mut second = attach(&registry, "two", command, true);
    let output = read_until(&mut second, "end");
    // A leak would show another session's socket, eventfd or PTY master.
    let listing = output.split("begin").nth(1).unwrap();
    for leak in ["socket:", "eventfd", "ptmx"] {
        assert!(!listing.contains(leak), "{output}");
    }
    assert!(listing.contains("/dev/pts/"), "{output}");
    assert_eq!(kill(&registry, "one"), ServerMessage::Killed);
}

// S1: a large replay is paced by the reader; one that stops reading is detached.
#[test]
fn replay_is_paced_and_a_stalled_reader_is_detached() {
    let registry = registry(|limits| {
        limits.scrollback = 2 << 20;
        // Long enough that a starved reader thread still keeps up with the replay.
        limits.stall = Duration::from_secs(3);
    });
    let command = "head -c 1048576 /dev/zero | tr '\\0' x; echo; echo done; read x; yes";
    let mut host = attach(&registry, "big", command, true);
    read_until(&mut host, "done");
    send(&mut host, &ClientMessage::Close);
    wait_for("detach", || {
        list(&registry).first().is_some_and(|s| !s.attached)
    });
    let mut slow = attach(&registry, "big", "", false);
    let mut replayed = 0;
    loop {
        thread::sleep(Duration::from_millis(1));
        let ServerMessage::Output { data } = read_frame::<_, ServerMessage>(&mut slow).unwrap()
        else {
            panic!("replay was interrupted");
        };
        let chunk = decode_data(&data).unwrap();
        replayed += chunk.len();
        if String::from_utf8_lossy(&chunk).contains("done") {
            break;
        }
    }
    assert!(replayed > 1_000_000, "{replayed}");
    input(&mut slow, "go\n");
    // `yes` blocks behind a reader that stops reading, which is detached, not killed.
    wait_for("slow detach", || {
        list(&registry).first().is_some_and(|s| !s.attached)
    });
    let mut rest = Vec::new();
    let _ = slow.read_to_end(&mut rest);
    let mut frames = rest.as_slice();
    let mut last = None;
    while let Ok(message) = read_frame::<_, ServerMessage>(&mut frames) {
        last = Some(message);
    }
    assert_eq!(
        last,
        Some(ServerMessage::Detached {
            reason: DetachReason::Slow
        })
    );
    assert_eq!(list(&registry)[0].state, SessionState::Running);
    assert_eq!(kill(&registry, "big"), ServerMessage::Killed);
}

#[test]
fn reserved_and_invalid_names_are_refused() {
    let registry = registry(|_| {});
    // `main` never creates: without workload.tty there is no main process to attach.
    for (name, expected) in [("main", "has no terminal"), ("Bad", "session names")] {
        let (mut host, handle) = connect(&registry, &attach_message(name, "true", (24, 80)));
        let ServerMessage::Error { message } = read_frame::<_, ServerMessage>(&mut host).unwrap()
        else {
            panic!("expected an error");
        };
        assert!(message.contains(expected), "{message}");
        assert!(handle.join().unwrap().is_err());
    }
    assert!(list(&registry).is_empty());
}

#[test]
fn limits_file_is_bounded_and_validated() {
    let limits =
        Limits::parse(r#"{"max_sessions":3,"scrollback_kib":64,"detached_timeout_secs":9}"#)
            .unwrap();
    assert_eq!(limits.max_sessions, 3);
    assert_eq!(limits.scrollback, 65_536);
    assert_eq!(limits.detached_timeout, Some(Duration::from_secs(9)));
    assert_eq!(Limits::parse("{}").unwrap().detached_timeout, None);
    for text in [
        r#"{"max_sessions":0}"#.to_string(),
        r#"{"scrollback_kib":5000}"#.into(),
        r#"{"unknown":1}"#.into(),
        format!(r#"{{"max_sessions":1{}}}"#, " ".repeat(5000)),
    ] {
        assert!(Limits::parse(&text).is_err(), "{text}");
    }
}

// An ephemeral shell on its own connection thread, as the web shell's plain `Open` starts it.
fn open(
    registry: &Arc<Registry>,
    command: &str,
) -> (UnixStream, thread::JoinHandle<io::Result<()>>) {
    let open = ClientMessage::Open {
        version: firemage_guest_protocol::VERSION,
        command: vec!["/bin/sh".into(), "-c".into(), command.into()],
        rows: 24,
        cols: 80,
    };
    let (mut host, handle) = connect(registry, &open);
    assert_eq!(
        read_frame::<_, ServerMessage>(&mut host).unwrap(),
        ServerMessage::Ready
    );
    (host, handle)
}

// Sends input until the guest stops taking it, which means input is paused.
fn fill_input(host: &mut UnixStream) {
    host.set_write_timeout(Some(Duration::from_secs(1)))
        .unwrap();
    let data = encode_data(&[b'a'; 16384]);
    let mut frame = Vec::new();
    write_frame(&mut frame, &ClientMessage::Input { data }).unwrap();
    for _ in 0..64 {
        if host.write_all(&frame).is_err() {
            return;
        }
    }
    panic!("the guest took 1 MiB of input a program never read");
}

// F1: a client that leaves while its input is paused is still noticed.
#[test]
fn hangup_while_input_is_paused_detaches_or_ends_the_shell() {
    let registry = registry(|_| {});
    let command = "stty raw -echo; echo ready; sleep 60";
    let mut host = attach(&registry, "stuck", command, true);
    read_until(&mut host, "ready");
    fill_input(&mut host);
    drop(host);
    wait_for("detach", || {
        list(&registry).first().is_some_and(|s| !s.attached)
    });
    assert_eq!(kill(&registry, "stuck"), ServerMessage::Killed);
    let (mut host, handle) = open(&registry, command);
    read_until(&mut host, "ready");
    fill_input(&mut host);
    drop(host);
    let deadline = Instant::now() + Duration::from_secs(1);
    wait_for("ephemeral end", || handle.is_finished());
    assert!(Instant::now() < deadline, "the ephemeral slot was held");
}

// F7: an ephemeral shell paces its output to a slow reader instead of ending.
#[test]
fn ephemeral_slow_reader_receives_every_byte() {
    let registry = registry(|_| {});
    let command = "head -c 2097152 /dev/zero | tr '\\0' x; echo; echo done";
    let (mut host, _) = open(&registry, command);
    let mut received = 0;
    loop {
        thread::sleep(Duration::from_millis(2));
        let ServerMessage::Output { data } = read_frame::<_, ServerMessage>(&mut host).unwrap()
        else {
            panic!("output was interrupted after {received} bytes");
        };
        let chunk = decode_data(&data).unwrap();
        received += chunk.iter().filter(|&&byte| byte == b'x').count();
        if String::from_utf8_lossy(&chunk).contains("done") {
            break;
        }
    }
    assert_eq!(received, 2 << 20);
}

// F7: an ephemeral reader that stops reading ends the shell and still hears why.
#[test]
fn ephemeral_stalled_reader_ends_with_an_error() {
    let registry = registry(|limits| {
        limits.stall = Duration::from_millis(500);
        limits.max_sessions = 1;
    });
    let (mut host, handle) = open(&registry, "yes");
    // The owner frees the only slot before it lingers for the reader.
    wait_for("free slot", || registry.reserve_ephemeral().is_ok());
    let mut rest = Vec::new();
    let _ = host.read_to_end(&mut rest);
    let mut frames = rest.as_slice();
    let mut last = None;
    while let Ok(message) = read_frame::<_, ServerMessage>(&mut frames) {
        last = Some(message);
    }
    let message = "terminal client is too slow".to_string();
    assert_eq!(last, Some(ServerMessage::Error { message }));
    assert!(handle.join().unwrap().is_err());
}

// F7: `release` frees a starting name, or a running one only for its own session.
#[test]
fn release_frees_only_the_holder() {
    let registry = registry(|_| {});
    let session = |name: &str| {
        let command = ["/bin/sh".to_string()];
        Arc::new(super::session::Session::new(name.into(), &command, None, (24, 80)).unwrap())
    };
    registry.reserve_starting("new");
    registry.release("new", Some(&session("new")));
    assert!(
        registry.is_named("new"),
        "a session released a starting name"
    );
    registry.release("new", None);
    assert!(!registry.is_named("new"));
    let (held, other) = (session("run"), session("run"));
    registry.publish(held.clone());
    registry.release("run", None);
    registry.release("run", Some(&other));
    assert!(
        registry.running("run").is_some(),
        "another holder released the name"
    );
    registry.release("run", Some(&held));
    assert!(!registry.is_named("run"));
}

// F6: `--terminal-config` wins over the seed, the seed over the defaults.
#[test]
fn limits_resolve_flag_then_seed_then_defaults() {
    let directory = tempfile::tempdir().unwrap();
    let flag = directory.path().join("flag.json");
    let seeded = directory.path().join("terminal.json");
    let missing = directory.path().join("missing.json");
    std::fs::write(&flag, r#"{"max_sessions":2}"#).unwrap();
    std::fs::write(&seeded, r#"{"max_sessions":5}"#).unwrap();
    let resolved = |flag: Option<&std::path::Path>, seeded: &std::path::Path| {
        Limits::resolve(flag, seeded).map(|limits| limits.max_sessions)
    };
    assert_eq!(resolved(Some(&flag), &seeded).unwrap(), 2);
    assert_eq!(resolved(None, &seeded).unwrap(), 5);
    let defaults = Limits::default().max_sessions;
    assert_eq!(resolved(None, &missing).unwrap(), defaults);
    // A named file must exist; only the seed is optional.
    assert!(resolved(Some(&missing), &seeded).is_err());
}

// S3: a program that closes its terminal drops pending input, so a later `Detach` is read.
#[test]
fn closed_terminal_drops_pending_input_so_detach_is_read() {
    let registry = registry(|_| {});
    let command =
        "stty raw -echo; echo ready; sleep 0.5; exec </dev/null >/dev/null 2>&1; sleep 60";
    let mut host = attach(&registry, "closed", command, true);
    read_until(&mut host, "ready");
    let mut writer = host.try_clone().unwrap();
    let paste = thread::spawn(move || {
        let data = encode_data(&[b'a'; 16384]);
        for _ in 0..32 {
            send(&mut writer, &ClientMessage::Input { data: data.clone() });
        }
        send(&mut writer, &ClientMessage::Detach);
    });
    assert_eq!(
        next_non_output(&mut host),
        ServerMessage::Detached {
            reason: DetachReason::Requested
        }
    );
    paste.join().unwrap();
    assert_eq!(kill(&registry, "closed"), ServerMessage::Killed);
}

#[test]
fn serial_copy_skips_ahead_with_one_notice_instead_of_blocking() {
    use std::os::fd::FromRawFd;
    let mut fds = [0; 2];
    assert_eq!(
        unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_NONBLOCK | libc::O_CLOEXEC) },
        0
    );
    let mut reader = unsafe { File::from_raw_fd(fds[0]) };
    let mut writer = unsafe { File::from_raw_fd(fds[1]) };
    let now = Instant::now();
    let mut tee = super::tee::Tee::new(writer.try_clone().unwrap(), now);
    let mut ring = Ring::new(16);
    let mut drained = || {
        let mut bytes = Vec::new();
        let mut buffer = [0; 65536];
        while let Ok(count) = reader.read(&mut buffer) {
            bytes.extend_from_slice(&buffer[..count]);
        }
        String::from_utf8_lossy(&bytes).into_owned()
    };
    ring.push(b"first\n");
    tee.feed(&ring, now);
    assert!(tee.is_caught_up(&ring));
    assert_eq!(drained(), "first\n");
    // A full console: the copy falls off the ring while the PTY side keeps going.
    while writer.write(&[b'.'; 4096]).is_ok() {}
    ring.push(b"lost output that the ring drops\n");
    tee.feed(&ring, now);
    assert!(!tee.is_caught_up(&ring));
    drained();
    tee.feed(&ring, now);
    assert_eq!(drained(), "\r\n[firemage] serial output truncated\r\n");
    ring.push(b"next\n");
    tee.feed(&ring, now);
    assert_eq!(drained(), "next\n");
}

#[test]
fn serial_copy_is_rate_limited_after_a_burst() {
    let dir = tempfile::tempdir().unwrap();
    let console = File::create(dir.path().join("console")).unwrap();
    let start = Instant::now();
    let mut tee = super::tee::Tee::new(console, start);
    let mut ring = Ring::new(1 << 20);
    ring.push(&[b'x'; 200 * 1024]);
    tee.feed(&ring, start);
    let written = std::fs::metadata(dir.path().join("console")).unwrap().len();
    assert_eq!(written, 64 * 1024);
    assert!(!tee.is_writable(&ring));
    // A spent budget wakes the owner for a 2 KiB chunk, not every few bytes.
    let wake = tee.refill_at(&ring).unwrap() - start;
    assert_eq!(wake, Duration::from_millis(125));
    tee.feed(&ring, start + Duration::from_millis(100));
    let more = std::fs::metadata(dir.path().join("console")).unwrap().len() - written;
    // 16 KiB/s: far less than the 136 KiB still waiting.
    assert_eq!(more, 1638);
}

#[test]
fn serial_copy_favors_the_tail_once_the_program_is_gone() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("console");
    let now = Instant::now();
    let mut tee = super::tee::Tee::new(File::create(&path).unwrap(), now);
    let mut ring = Ring::new(1 << 20);
    for index in 0..4000 {
        ring.push(format!("line {index:05} {}\n", "x".repeat(40)).as_bytes());
    }
    tee.feed(&ring, now);
    ring.push(b"LAST-MARKER\n");
    // A copy that can finish in time keeps its place.
    tee.favor_tail(&ring, Duration::from_secs(60), now);
    assert!(!tee.is_writable(&ring));
    tee.favor_tail(&ring, Duration::from_secs(3), now);
    tee.feed(&ring, now);
    assert!(tee.is_caught_up(&ring));
    let console = std::fs::read_to_string(&path).unwrap();
    let (head, tail) = console
        .split_once("[firemage] serial output truncated\r\n")
        .unwrap();
    assert!(head.starts_with("line 00000"));
    assert!(
        tail.starts_with("line ") && tail.ends_with("LAST-MARKER\n"),
        "{tail:?}"
    );
}

#[test]
fn serial_copy_tail_never_steps_back() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("console");
    let now = Instant::now();
    let mut tee = super::tee::Tee::new(File::create(&path).unwrap(), now);
    let mut ring = Ring::new(1 << 20);
    let mut expected = Vec::new();
    for index in 0..1500 {
        let line = format!("line {index:05} {}\n", "x".repeat(40));
        expected.extend_from_slice(line.as_bytes());
        ring.push(line.as_bytes());
    }
    // The burst covers most of it, leaving a lag under the tail with a spent budget.
    tee.feed(&ring, now);
    assert!(!tee.is_caught_up(&ring));
    tee.favor_tail(&ring, Duration::ZERO, now);
    tee.feed(&ring, now);
    assert!(tee.is_caught_up(&ring));
    let console = std::fs::read(&path).unwrap();
    assert_eq!(console, expected);
}

#[test]
fn leftover_drain_stops_reading_over_budget() {
    let (master, slave) = crate::session::open_pty(24, 80).unwrap();
    crate::session::nonblocking(&master).unwrap();
    crate::session::nonblocking(&slave).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("console");
    let started = Instant::now();
    let mut budget = super::budget::Budget::new(started);
    let full = budget.available(started);
    budget.spend(full);
    let console = File::create(&path).unwrap();
    thread::spawn(move || super::leader::leftover(master, Some(console), budget));
    let mut written = 0;
    let deadline = Instant::now() + Duration::from_millis(500);
    while Instant::now() < deadline {
        match (&slave).write(&[b'y'; 4096]) {
            Ok(count) => written += count,
            Err(_) => thread::sleep(Duration::from_millis(10)),
        }
    }
    // The writer blocks on the full terminal instead of spinning at console speed.
    let copied = std::fs::metadata(&path).unwrap().len() as usize;
    let permitted = (started.elapsed().as_secs_f64() * 16_384.0) as usize + 2048;
    assert!(copied <= permitted, "{copied} exceeds {permitted}");
    assert!(written < copied + 64 * 1024, "{written}");
    drop(slave);
}

#[test]
fn terminal_disable_stops_named_and_ephemeral_sessions_and_blocks_admission() {
    let registry = registry(|limits| limits.kill_grace = Duration::from_millis(20));
    let mut named = attach(&registry, "disable", "printf ready; sleep 60", true);
    read_until(&mut named, "ready");
    let (mut ephemeral, owner) = connect(
        &registry,
        &ClientMessage::Open {
            version: firemage_guest_protocol::VERSION,
            command: vec![
                "/bin/sh".into(),
                "-c".into(),
                "printf ephemeral; sleep 60".into(),
            ],
            rows: 24,
            cols: 80,
        },
    );
    assert!(matches!(
        read_frame::<_, ServerMessage>(&mut ephemeral).unwrap(),
        ServerMessage::Ready
    ));
    read_until(&mut ephemeral, "ephemeral");
    registry.disable().unwrap();
    assert!(!registry.is_enabled());
    assert!(registry.reserve_ephemeral().is_err());
    assert!(registry.list().is_empty());
    drop(named);
    drop(ephemeral);
    owner.join().unwrap().unwrap();
}
