#![allow(unsafe_code)]
use super::{
    Registration,
    fd::{is_pty_master, recv_with_fd, send_with_fds},
    listen,
    run::{Options, run},
};
use crate::{
    listener::Permit,
    session::{Limits, Registry},
};
use firemage_guest_protocol::{
    ClientMessage, MAIN_DONE_WAIT, MainConfig, MainReply, MainRequest, SESSION_VERSION,
    ServerMessage, SessionState, decode_data, encode_data, read_frame, write_frame,
};
use std::{
    fs::File,
    os::{
        fd::{AsRawFd, OwnedFd},
        unix::{
            fs::PermissionsExt,
            net::{UnixListener, UnixStream},
        },
    },
    path::{Path, PathBuf},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

fn command(script: &str) -> Vec<String> {
    vec!["/bin/sh".into(), "-c".into(), script.into()]
}

fn euid() -> u32 {
    unsafe { libc::geteuid() }
}

// A helper registry serving `main`, listening under `dir`, copying the console to `console`.
fn helper(dir: &Path, adjust: impl FnOnce(&mut Limits), peer: u32) -> (Arc<Registry>, PathBuf) {
    let mut limits = Limits {
        main: Some(MainConfig { serial: true }),
        ..Default::default()
    };
    adjust(&mut limits);
    let registry = Registry::new(limits);
    let socket = dir.join("shell/main.sock");
    let registration = Registration {
        socket: socket.clone(),
        peer_uid: peer,
        console: Some(dir.join("console")),
    };
    std::fs::write(dir.join("console"), b"").unwrap();
    listen(registry.clone(), registration).unwrap();
    (registry, socket)
}

// The production connect window: it also bounds the wait for `Registered`, so a short one
// fails registration whenever the host stalls.
fn options(socket: &Path, output: Option<File>) -> Options {
    Options {
        socket: socket.into(),
        peer_uid: euid(),
        done_wait: Duration::from_secs(5),
        output,
        ..Options::default()
    }
}

// Runs `--main` on its own thread.
fn start(script: &str, options: Options) -> thread::JoinHandle<i32> {
    let command = command(script);
    thread::spawn(move || run(&command, &options).unwrap())
}

fn connect(registry: &Arc<Registry>, message: &ClientMessage) -> UnixStream {
    let (mut host, guest) = UnixStream::pair().unwrap();
    host.set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let handler = crate::session::handler(registry.clone());
    let guest = File::from(OwnedFd::from(guest));
    thread::spawn(move || handler(guest, Permit::unlimited()));
    write_frame(&mut host, message).unwrap();
    host
}

fn attach_main(registry: &Arc<Registry>) -> UnixStream {
    connect(
        registry,
        &ClientMessage::Attach {
            version: SESSION_VERSION,
            session: Some("main".into()),
            command: vec!["/bin/sh".into()],
            user: None,
            cwd: None,
            rows: 30,
            cols: 90,
        },
    )
}

fn main_state(registry: &Arc<Registry>) -> Option<firemage_guest_protocol::SessionInfo> {
    let mut host = connect(
        registry,
        &ClientMessage::List {
            version: SESSION_VERSION,
        },
    );
    let ServerMessage::Sessions { sessions } = read_frame(&mut host).unwrap() else {
        panic!("expected sessions");
    };
    sessions.into_iter().find(|session| session.name == "main")
}

fn wait_for(what: &str, mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !condition() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(20));
    }
}

// Output frames until a non-output frame, which is returned with the text.
fn read_rest(host: &mut UnixStream) -> (String, ServerMessage) {
    let mut output = String::new();
    loop {
        match read_frame::<_, ServerMessage>(host).unwrap() {
            ServerMessage::Output { data } => {
                output.push_str(&String::from_utf8_lossy(&decode_data(&data).unwrap()))
            }
            message => return (output, message),
        }
    }
}

fn read_until(host: &mut UnixStream, needle: &str) -> String {
    let mut output = String::new();
    while !output.contains(needle) {
        let ServerMessage::Output { data } = read_frame(host).unwrap() else {
            panic!("expected output before {needle:?}: {output:?}");
        };
        output.push_str(&String::from_utf8_lossy(&decode_data(&data).unwrap()));
    }
    output
}

#[test]
fn a_pty_master_crosses_the_socket_and_other_descriptors_are_refused() {
    let (master, slave) = crate::session::open_pty(24, 80).unwrap();
    let (left, right) = UnixStream::pair().unwrap();
    send_with_fds(&left, b"hello", &[master.as_raw_fd()]).unwrap();
    let mut buffer = [0; 16];
    let (count, fd) = recv_with_fd(&right, &mut buffer).unwrap();
    assert_eq!(&buffer[..count], b"hello");
    assert!(is_pty_master(fd.as_raw_fd()));
    assert!(!is_pty_master(slave.as_raw_fd()));
    send_with_fds(&left, b"x", &[master.as_raw_fd(), slave.as_raw_fd()]).unwrap();
    assert!(recv_with_fd(&right, &mut buffer).is_err());
    use std::io::Write;
    (&left).write_all(b"y").unwrap();
    assert!(recv_with_fd(&right, &mut buffer).is_err());
}

#[test]
fn without_a_helper_the_status_passes_through_and_output_is_drained() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("none.sock");
    let log = dir.path().join("log");
    let absent = |output: Option<File>| Options {
        connect_window: Duration::ZERO,
        ..options(&missing, output)
    };
    let code = |script: &str| {
        let output = File::create(&log).unwrap();
        run(&command(script), &absent(Some(output))).unwrap()
    };
    assert_eq!(
        code("test -t 0 && test -t 1 && test -n \"$TERM\" && echo on-a-pty"),
        0
    );
    let text = std::fs::read_to_string(&log).unwrap();
    assert!(text.contains("on-a-pty"), "{text:?}");
    assert_eq!(code("exit 7"), 7);
    assert_eq!(code("kill -TERM $$"), 128 + libc::SIGTERM);
    let output = File::create(&log).unwrap();
    let missing_program = vec!["/no/such/program".into()];
    assert_eq!(run(&missing_program, &absent(Some(output))).unwrap(), 127);
    assert!(
        std::fs::read_to_string(&log)
            .unwrap()
            .contains("cannot start /no/such/program")
    );
    let script = dir.path().join("plain");
    std::fs::write(&script, "echo no").unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o644)).unwrap();
    let not_executable = vec![script.to_string_lossy().into_owned()];
    assert_eq!(run(&not_executable, &absent(None)).unwrap(), 126);
}

#[test]
fn main_registers_and_delivers_its_last_output_before_done() {
    let dir = tempfile::tempdir().unwrap();
    let (registry, socket) = helper(dir.path(), |_| {}, euid());
    let mut host = attach_main(&registry);
    assert!(
        matches!(read_frame(&mut host).unwrap(), ServerMessage::Error { message } if message.contains("not started yet"))
    );
    let runner = start(
        "echo ready; read line; printf 'done-%s' \"$line\"; exit 5",
        options(&socket, None),
    );
    wait_for("main registered", || main_state(&registry).is_some());
    let mut host = attach_main(&registry);
    let greeting = ServerMessage::Attached {
        session: Some("main".into()),
        created: false,
    };
    assert_eq!(read_frame::<_, ServerMessage>(&mut host).unwrap(), greeting);
    read_until(&mut host, "ready");
    let data = encode_data(b"go\n");
    write_frame(&mut host, &ClientMessage::Input { data }).unwrap();
    let (output, last) = read_rest(&mut host);
    assert!(output.contains("done-go"), "{output:?}");
    assert_eq!(
        last,
        ServerMessage::Exit {
            code: Some(5),
            signal: None
        }
    );
    assert_eq!(runner.join().unwrap(), 5);
    // `Done` came after the console copy, so the serial log already holds the last bytes.
    let console = std::fs::read_to_string(dir.path().join("console")).unwrap();
    assert!(
        console.contains("ready\r\n") && console.contains("done-go"),
        "{console:?}"
    );
    // The registry retires the entry only after delivering `Exit`, so the tombstone can lag it.
    wait_for("main exited", || {
        main_state(&registry).is_some_and(|session| session.state == SessionState::Exited)
    });
    let listed = main_state(&registry).unwrap();
    assert_eq!(listed.exit.unwrap().code, Some(5));
    // The tombstone stays for every later attach.
    for _ in 0..2 {
        let mut host = attach_main(&registry);
        assert_eq!(read_frame::<_, ServerMessage>(&mut host).unwrap(), greeting);
        let (output, last) = read_rest(&mut host);
        assert!(output.contains("done-go"), "{output:?}");
        assert_eq!(
            last,
            ServerMessage::Exit {
                code: Some(5),
                signal: None
            }
        );
    }
}

#[test]
fn main_is_never_timed_out_killed_or_counted_as_a_session() {
    let dir = tempfile::tempdir().unwrap();
    let adjust = |limits: &mut Limits| {
        limits.detached_timeout = Some(Duration::from_millis(50));
        limits.max_sessions = 1;
    };
    let (registry, socket) = helper(dir.path(), adjust, euid());
    let script = "trap 'echo got-hup' HUP; echo ready; read line; echo \"bye-$line\"; exit 3";
    let runner = start(script, options(&socket, None));
    wait_for("main registered", || main_state(&registry).is_some());
    thread::sleep(Duration::from_millis(300));
    assert_eq!(main_state(&registry).unwrap().state, SessionState::Running);
    let kill = ClientMessage::Kill {
        version: SESSION_VERSION,
        session: "main".into(),
    };
    let reply = read_frame(&mut connect(&registry, &kill)).unwrap();
    assert!(matches!(reply, ServerMessage::Error { message } if message.contains("vm stop")));
    // The one session slot is still free for a named session.
    let named = ClientMessage::Attach {
        version: SESSION_VERSION,
        session: Some("work".into()),
        command: command("echo work-ready; sleep 5"),
        user: None,
        cwd: None,
        rows: 24,
        cols: 80,
    };
    let mut named = connect(&registry, &named);
    let greeting = read_frame(&mut named).unwrap();
    assert!(matches!(
        greeting,
        ServerMessage::Attached { created: true, .. }
    ));
    read_until(&mut named, "work-ready");
    let mut host = attach_main(&registry);
    read_frame::<_, ServerMessage>(&mut host).unwrap();
    let data = encode_data(b"now\n");
    write_frame(&mut host, &ClientMessage::Input { data }).unwrap();
    let (output, last) = read_rest(&mut host);
    assert!(
        output.contains("bye-now") && !output.contains("got-hup"),
        "{output:?}"
    );
    assert_eq!(
        last,
        ServerMessage::Exit {
            code: Some(3),
            signal: None
        }
    );
    assert_eq!(runner.join().unwrap(), 3);
}

#[test]
fn only_one_root_registration_is_accepted() {
    let dir = tempfile::tempdir().unwrap();
    let (registry, socket) = helper(dir.path(), |_| {}, euid());
    let first = start("read line; exit 0", options(&socket, None));
    wait_for("main registered", || main_state(&registry).is_some());
    let log = dir.path().join("second");
    let second = run(
        &command("echo second-ran; exit 4"),
        &options(&socket, Some(File::create(&log).unwrap())),
    );
    assert_eq!(second.unwrap(), 4);
    assert!(
        std::fs::read_to_string(&log)
            .unwrap()
            .contains("second-ran")
    );
    let mut host = attach_main(&registry);
    read_frame::<_, ServerMessage>(&mut host).unwrap();
    let data = encode_data(b"\n");
    write_frame(&mut host, &ClientMessage::Input { data }).unwrap();
    assert_eq!(
        read_rest(&mut host).1,
        ServerMessage::Exit {
            code: Some(0),
            signal: None
        }
    );
    assert_eq!(first.join().unwrap(), 0);

    let other = tempfile::tempdir().unwrap();
    let (registry, socket) = helper(other.path(), |_| {}, euid() + 1);
    let log = other.path().join("log");
    let refused = run(
        &command("echo refused-ran"),
        &options(&socket, Some(File::create(&log).unwrap())),
    );
    assert_eq!(refused.unwrap(), 0);
    assert!(
        std::fs::read_to_string(&log)
            .unwrap()
            .contains("refused-ran")
    );
    assert!(main_state(&registry).is_none());
}

#[test]
fn a_helper_that_goes_away_leaves_the_pty_to_main() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("main.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    // A helper that registers the PTY and then disappears without reading it.
    let helper = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut buffer = [0; 4096];
        let (_, master) = recv_with_fd(&stream, &mut buffer).unwrap();
        let mut reply = stream.try_clone().unwrap();
        write_frame(&mut reply, &MainReply::Registered).unwrap();
        thread::sleep(Duration::from_millis(200));
        drop((stream, master));
    });
    let log = dir.path().join("log");
    let script = "sleep 0.5; i=0; while [ $i -lt 200 ]; do echo tick-$i; i=$((i+1)); done; exit 6";
    let code = run(
        &command(script),
        &options(&socket, Some(File::create(&log).unwrap())),
    );
    assert_eq!(code.unwrap(), 6);
    helper.join().unwrap();
    // Registered first, so everything after the helper left reached the console copy.
    let text = std::fs::read_to_string(&log).unwrap();
    assert!(
        text.contains("tick-0") && text.contains("tick-199"),
        "{text:?}"
    );
}

#[test]
fn a_long_command_registers_with_only_its_program() {
    let dir = tempfile::tempdir().unwrap();
    let (registry, socket) = helper(dir.path(), |_| {}, euid());
    let script = format!(": {}; echo long-ready; read line; exit 0", "x".repeat(6000));
    let runner = start(&script, options(&socket, None));
    wait_for("main registered", || main_state(&registry).is_some());
    assert_eq!(main_state(&registry).unwrap().program, "/bin/sh");
    let mut host = attach_main(&registry);
    read_frame::<_, ServerMessage>(&mut host).unwrap();
    read_until(&mut host, "long-ready");
    let data = encode_data(b"\n");
    write_frame(&mut host, &ClientMessage::Input { data }).unwrap();
    let exit = ServerMessage::Exit {
        code: Some(0),
        signal: None,
    };
    assert_eq!(read_rest(&mut host).1, exit);
    assert_eq!(runner.join().unwrap(), 0);
}

#[test]
fn a_chatty_job_keeps_its_tail_in_the_serial_copy() {
    let dir = tempfile::tempdir().unwrap();
    let (_registry, socket) = helper(dir.path(), |_| {}, euid());
    let script = "yes chatty-output-line | head -n 40000; echo TAIL-MARKER; exit 2";
    assert_eq!(start(script, options(&socket, None)).join().unwrap(), 2);
    // `Done` followed the tail, so the console already holds it.
    let console = std::fs::read_to_string(dir.path().join("console")).unwrap();
    let (_, tail) = console
        .split_once("[firemage] serial output truncated")
        .unwrap();
    assert!(tail.contains("TAIL-MARKER"), "{} bytes", console.len());
}

#[test]
fn done_arrives_in_time_while_an_attacher_stalls() {
    let dir = tempfile::tempdir().unwrap();
    let adjust = |limits: &mut Limits| limits.stall = Duration::from_secs(30);
    let (registry, socket) = helper(dir.path(), adjust, euid());
    let pid = dir.path().join("pid");
    let log = dir.path().join("log");
    let script = format!("echo $$ > {}; exec yes flood", pid.display());
    let runner = start(&script, options(&socket, Some(File::create(&log).unwrap())));
    wait_for("main registered", || main_state(&registry).is_some());
    // Registration precedes workload execution; its PID file must be ready before we stall output.
    wait_for("main workload started", || {
        std::fs::read_to_string(&pid).is_ok_and(|value| value.trim().parse::<i32>().is_ok())
    });
    // Never read: the socket and the ring fill, and the helper pauses the PTY.
    let host = attach_main(&registry);
    thread::sleep(Duration::from_secs(1));
    let pid: i32 = std::fs::read_to_string(&pid)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let killed = Instant::now();
    assert_eq!(unsafe { libc::kill(pid, libc::SIGKILL) }, 0);
    assert_eq!(runner.join().unwrap(), 128 + libc::SIGKILL);
    assert!(killed.elapsed() < MAIN_DONE_WAIT, "{:?}", killed.elapsed());
    // `Done` arrived, so `--main` never drained the PTY itself.
    assert_eq!(std::fs::metadata(&log).unwrap().len(), 0);
    drop(host);
}

#[test]
fn processes_left_behind_keep_writing_after_done() {
    let dir = tempfile::tempdir().unwrap();
    let (_registry, socket) = helper(dir.path(), |_| {}, euid());
    let mark = dir.path().join("mark");
    let script = format!(
        "trap '' HUP; (sleep 0.5; i=0; while [ $i -lt 2000 ]; do echo late-$i; i=$((i+1)); done; echo late-end; touch {m}) & exit 0",
        m = mark.display()
    );
    assert_eq!(start(&script, options(&socket, None)).join().unwrap(), 0);
    // 20 KB is more than the terminal holds: only the drain thread lets the writer finish.
    wait_for("leftover finished", || mark.exists());
    wait_for("late output on the console", || {
        std::fs::read_to_string(dir.path().join("console"))
            .unwrap()
            .contains("late-end")
    });
}

#[test]
fn main_refuses_a_listener_of_another_uid() {
    let dir = tempfile::tempdir().unwrap();
    let (registry, socket) = helper(dir.path(), |_| {}, euid());
    let log = dir.path().join("log");
    let mut options = options(&socket, Some(File::create(&log).unwrap()));
    options.peer_uid = euid() + 1;
    assert_eq!(run(&command("echo own-console"), &options).unwrap(), 0);
    let text = std::fs::read_to_string(&log).unwrap();
    assert!(text.contains("own-console"), "{text:?}");
    assert!(main_state(&registry).is_none());
}

#[test]
fn a_descriptor_that_is_not_a_pty_master_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (registry, socket) = helper(dir.path(), |_| {}, euid());
    let (_, slave) = crate::session::open_pty(24, 80).unwrap();
    let pipe = File::open("/dev/null").unwrap();
    for fd in [slave.as_raw_fd(), pipe.as_raw_fd()] {
        let mut stream = UnixStream::connect(&socket).unwrap();
        let mut frame = Vec::new();
        let register = MainRequest::Register {
            program: "/bin/sh".into(),
        };
        write_frame(&mut frame, &register).unwrap();
        send_with_fds(&stream, &frame, &[fd]).unwrap();
        let reply = read_frame(&mut stream).unwrap();
        assert!(
            matches!(&reply, MainReply::Error { message } if message.contains("not a terminal master")),
            "{reply:?}"
        );
    }
    assert!(main_state(&registry).is_none());
}

mod shutdown;
