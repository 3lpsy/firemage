#![allow(unsafe_code)]
use firemage_guest_protocol::{
    ClientMessage, SESSION_VERSION, ServerMessage, VERSION, decode_data, encode_data, read_frame,
    write_frame,
};
use std::{fs::File, io, os::fd::OwnedFd, os::unix::net::UnixStream, thread, time::Duration};

// A connection to a fresh registry with default limits.
fn serve(guest: File) -> io::Result<()> {
    let registry = super::Registry::new(super::Limits::default());
    super::service::serve(&registry, guest, crate::listener::Permit::unlimited())
}

fn connection(command: &[&str]) -> (UnixStream, thread::JoinHandle<io::Result<()>>) {
    let (mut host, guest) = UnixStream::pair().unwrap();
    host.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let guest = File::from(OwnedFd::from(guest));
    let session = thread::spawn(move || serve(guest));
    write_frame(
        &mut host,
        &ClientMessage::Open {
            version: VERSION,
            command: command.iter().map(|value| (*value).into()).collect(),
            rows: 24,
            cols: 80,
        },
    )
    .unwrap();
    (host, session)
}

#[test]
fn pty_captures_stdout_stderr_and_exit_code() {
    let (mut host, session) = connection(&[
        "/bin/sh",
        "-c",
        "test -t 0 && test -t 1 && test -t 2; printf 'stdout'; printf 'stderr' >&2; exit 7",
    ]);
    assert_eq!(
        read_frame::<_, ServerMessage>(&mut host).unwrap(),
        ServerMessage::Ready
    );
    let mut output = Vec::new();
    loop {
        match read_frame::<_, ServerMessage>(&mut host).unwrap() {
            ServerMessage::Output { data } => output.extend(decode_data(&data).unwrap()),
            ServerMessage::Exit { code, .. } => {
                assert_eq!(code, Some(7));
                break;
            }
            message => panic!("unexpected message: {message:?}"),
        }
    }
    assert!(String::from_utf8_lossy(&output).contains("stdoutstderr"));
    session.join().unwrap().unwrap();
}

#[test]
fn input_and_resize_reach_controlling_terminal() {
    let (mut host, session) = connection(&[
        "/bin/sh",
        "-c",
        "read answer; stty size; printf 'answer=%s' \"$answer\"",
    ]);
    assert_eq!(
        read_frame::<_, ServerMessage>(&mut host).unwrap(),
        ServerMessage::Ready
    );
    write_frame(&mut host, &ClientMessage::Resize { rows: 37, cols: 91 }).unwrap();
    write_frame(
        &mut host,
        &ClientMessage::Input {
            data: encode_data(b"hello\n"),
        },
    )
    .unwrap();
    let mut output = Vec::new();
    loop {
        match read_frame::<_, ServerMessage>(&mut host).unwrap() {
            ServerMessage::Output { data } => output.extend(decode_data(&data).unwrap()),
            ServerMessage::Exit { code, .. } => {
                assert_eq!(code, Some(0));
                break;
            }
            message => panic!("unexpected message: {message:?}"),
        }
    }
    let output = String::from_utf8_lossy(&output);
    assert!(output.contains("37 91"), "{output}");
    assert!(output.contains("answer=hello"), "{output}");
    session.join().unwrap().unwrap();
}

#[test]
fn disconnect_kills_shell_and_its_foreground_job() {
    let (mut host, session) = connection(&[
        "/bin/sh",
        "-m",
        "-c",
        "sleep 60 & job=$!; printf '%s %s\\n' $$ \"$job\"; wait",
    ]);
    assert_eq!(
        read_frame::<_, ServerMessage>(&mut host).unwrap(),
        ServerMessage::Ready
    );
    let mut output = String::new();
    while !output.contains('\n') {
        let ServerMessage::Output { data } = read_frame::<_, ServerMessage>(&mut host).unwrap()
        else {
            panic!("expected shell and job PIDs");
        };
        output.push_str(&String::from_utf8(decode_data(&data).unwrap()).unwrap());
    }
    let pids: Vec<i32> = output
        .split_whitespace()
        .map(|pid| pid.parse().unwrap())
        .collect();
    let [pid, job] = pids[..] else {
        panic!("expected two PIDs: {output}");
    };
    assert_eq!(unsafe { libc::getsid(job) }, pid);
    assert_ne!(
        unsafe { libc::getpgid(job) },
        pid,
        "job must exercise session-member cleanup"
    );
    drop(host);
    session.join().unwrap().unwrap();
    assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while unsafe { libc::getsid(job) } == pid {
        let stat = std::fs::read_to_string(format!("/proc/{job}/stat")).unwrap_or_default();
        if stat
            .rsplit_once(')')
            .is_none_or(|(_, fields)| fields.split_whitespace().next() == Some("Z"))
        {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "shell job survived disconnect"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn malformed_open_cannot_start_a_session() {
    let (mut host, guest) = UnixStream::pair().unwrap();
    host.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let session = thread::spawn(move || serve(File::from(OwnedFd::from(guest))));
    write_frame(
        &mut host,
        &ClientMessage::Open {
            version: VERSION + 1,
            command: vec!["/bin/sh".into()],
            rows: 24,
            cols: 80,
        },
    )
    .unwrap();
    assert!(matches!(
        read_frame::<_, ServerMessage>(&mut host).unwrap(),
        ServerMessage::Error { .. }
    ));
    assert!(session.join().unwrap().is_err());
}

#[test]
fn incremental_frames_reject_invalid_length_before_allocation() {
    let mut bytes = Vec::new();
    write_frame(
        &mut bytes,
        &ClientMessage::Resize {
            rows: 30,
            cols: 100,
        },
    )
    .unwrap();
    let mut received = bytes[..2].to_vec();
    assert!(
        super::framing::next_message(&mut received)
            .unwrap()
            .is_none()
    );
    received.extend_from_slice(&bytes[2..bytes.len() - 1]);
    assert!(
        super::framing::next_message(&mut received)
            .unwrap()
            .is_none()
    );
    received.push(*bytes.last().unwrap());
    assert_eq!(
        super::framing::next_message(&mut received).unwrap(),
        Some(ClientMessage::Resize {
            rows: 30,
            cols: 100
        })
    );
    assert!(received.is_empty());
    received.extend_from_slice(&u32::MAX.to_be_bytes());
    assert!(super::framing::next_message(&mut received).is_err());
}

#[test]
fn control_c_interrupts_foreground_process() {
    let (mut host, session) = connection(&[
        "/bin/sh",
        "-c",
        "trap 'printf interrupted; exit 0' INT; /bin/sh -c 'printf ready; exec sleep 60'",
    ]);
    assert_eq!(
        read_frame::<_, ServerMessage>(&mut host).unwrap(),
        ServerMessage::Ready
    );
    let mut output = String::new();
    while !output.contains("ready") {
        let ServerMessage::Output { data } = read_frame::<_, ServerMessage>(&mut host).unwrap()
        else {
            panic!("expected ready output");
        };
        output.push_str(&String::from_utf8_lossy(&decode_data(&data).unwrap()));
    }
    write_frame(
        &mut host,
        &ClientMessage::Input {
            data: encode_data(&[3]),
        },
    )
    .unwrap();
    loop {
        match read_frame::<_, ServerMessage>(&mut host)
            .unwrap_or_else(|error| panic!("{error}: output={output:?}"))
        {
            ServerMessage::Output { data } => {
                output.push_str(&String::from_utf8_lossy(&decode_data(&data).unwrap()))
            }
            ServerMessage::Exit { code, .. } => {
                assert_eq!(code, Some(0));
                break;
            }
            message => panic!("unexpected message: {message:?}"),
        }
    }
    assert!(output.contains("interrupted"), "{output}");
    session.join().unwrap().unwrap();
}

#[test]
fn exited_shell_pid_remains_reserved_until_cleanup() {
    let shell = super::process::Shell::start(
        &["/bin/sh".into(), "-c".into(), "exit 17".into()],
        None,
        None,
        None,
        &Default::default(),
        24,
        80,
    )
    .unwrap();
    let pid = shell.child.id() as libc::pid_t;
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(status) = shell.exit_status().unwrap() {
            assert_eq!(status.code, Some(17));
            break;
        }
        assert!(std::time::Instant::now() < deadline, "shell did not exit");
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        unsafe { libc::kill(pid, 0) },
        0,
        "shell PID was reaped before cleanup"
    );
    assert_eq!(shell.exit_status().unwrap().unwrap().code, Some(17));
    drop(shell);
    assert_eq!(
        unsafe { libc::kill(pid, 0) },
        -1,
        "shell was not reaped during cleanup"
    );
}

fn attach(
    session: Option<&str>,
    command: &[&str],
) -> (UnixStream, thread::JoinHandle<io::Result<()>>) {
    attach_in(session, command, None)
}

fn attach_in(
    session: Option<&str>,
    command: &[&str],
    cwd: Option<&str>,
) -> (UnixStream, thread::JoinHandle<io::Result<()>>) {
    let (mut host, guest) = UnixStream::pair().unwrap();
    host.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let guest = File::from(OwnedFd::from(guest));
    let handle = thread::spawn(move || serve(guest));
    write_frame(
        &mut host,
        &ClientMessage::Attach {
            version: SESSION_VERSION,
            session: session.map(Into::into),
            command: command.iter().map(|value| (*value).into()).collect(),
            user: None,
            cwd: cwd.map(Into::into),
            rows: 24,
            cols: 80,
        },
    )
    .unwrap();
    (host, handle)
}

// Collects output until `Exit` and returns it with the reported status.
fn until_exit(host: &mut UnixStream) -> (String, Option<i32>, Option<i32>) {
    let mut output = Vec::new();
    loop {
        match read_frame::<_, ServerMessage>(host).unwrap() {
            ServerMessage::Output { data } => output.extend(decode_data(&data).unwrap()),
            ServerMessage::Exit { code, signal } => {
                return (String::from_utf8_lossy(&output).into(), code, signal);
            }
            message => panic!("unexpected message: {message:?}"),
        }
    }
}

#[test]
fn attach_runs_relative_program_and_reports_kill_signal() {
    let (mut host, session) = attach(None, &["sh", "-c", "printf attached; kill -9 $$"]);
    assert_eq!(
        read_frame::<_, ServerMessage>(&mut host).unwrap(),
        ServerMessage::Attached {
            session: None,
            created: true
        }
    );
    let (output, code, signal) = until_exit(&mut host);
    assert!(output.contains("attached"), "{output}");
    assert_eq!((code, signal), (None, Some(9)));
    session.join().unwrap().unwrap();
}

#[test]
fn new_sessions_apply_the_pushed_hardware_overlay() {
    let overlay = std::sync::Arc::new(super::Overlay::default());
    let address = "tcp://gateway.firemage.internal:20001";
    overlay.replace(
        [
            ("USBMUXD_SOCKET_ADDRESS".into(), Some(address.into())),
            ("DBUS_SYSTEM_BUS_ADDRESS".into(), None),
        ]
        .into(),
    );
    let mut command = std::process::Command::new("true");
    overlay.apply(&mut command);
    let removed = (std::ffi::OsStr::new("DBUS_SYSTEM_BUS_ADDRESS"), None);
    assert!(command.get_envs().any(|entry| entry == removed));

    let registry = super::Registry::with_overlay(super::Limits::default(), overlay);
    let (mut host, guest) = UnixStream::pair().unwrap();
    host.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let guest = File::from(OwnedFd::from(guest));
    let session = thread::spawn(move || {
        super::service::serve(&registry, guest, crate::listener::Permit::unlimited())
    });
    let script = "printf '<%s>' \"$USBMUXD_SOCKET_ADDRESS\"";
    write_frame(
        &mut host,
        &ClientMessage::Open {
            version: VERSION,
            command: vec!["/bin/sh".into(), "-c".into(), script.into()],
            rows: 24,
            cols: 80,
        },
    )
    .unwrap();
    assert_eq!(
        read_frame::<_, ServerMessage>(&mut host).unwrap(),
        ServerMessage::Ready
    );
    let (output, code, _) = until_exit(&mut host);
    assert!(output.contains(&format!("<{address}>")), "{output}");
    assert_eq!(code, Some(0));
    session.join().unwrap().unwrap();
}

#[test]
fn path_defaults_only_when_the_helper_has_none() {
    use super::process::{DEFAULT_PATH, default_path};
    use std::ffi::OsStr;
    assert_eq!(default_path(None), Some(DEFAULT_PATH));
    assert_eq!(default_path(Some(OsStr::new(""))), Some(DEFAULT_PATH));
    assert_eq!(default_path(Some(OsStr::new("/opt/conda/bin:/bin"))), None);
}

#[test]
fn guest_users_resolve_from_account_files() {
    use super::user::resolve_user_from;
    let passwd = "# comment\n+nis\nroot:x:0:0:root:/root:/bin/bash\nbroken:x:abc:1::/:/bin/sh\n\
        app:x:1000:1000::/home/app:/bin/sh\nnobody:x:65534:65534::/:/usr/sbin/nologin\n\
        app:x:2000:2000::/dup:/bin/sh\nshort:x:1\nempty:x:1001:1001:::\n\
        dup:x:1002:bad::/:/bin/sh\ndup:x:1003:1003::/:/bin/sh\n";
    let group = "tty:x:5:\nwheel:x:10:root,app\ndocker:x:998:app\nbad:x:nope:app\n";
    let app = resolve_user_from(passwd, group, "app").unwrap();
    assert_eq!((app.uid, app.gid), (1000, 1000));
    assert_eq!(app.groups, vec![1000, 10, 998]);
    assert_eq!((app.home.as_str(), app.tty_gid), ("/home/app", Some(5)));
    let by_uid = resolve_user_from(passwd, group, "65534").unwrap();
    assert_eq!(
        (by_uid.name.as_str(), by_uid.shell.as_str()),
        ("nobody", "/bin/sh")
    );
    let empty = resolve_user_from(passwd, "", "empty").unwrap();
    assert_eq!((empty.home.as_str(), empty.tty_gid), ("/", None));
    assert_eq!(resolve_user_from(passwd, group, "0").unwrap().name, "root");
    for missing in ["ghost", "broken", "short", "4242", "dup", "1002"] {
        let error = resolve_user_from(passwd, group, missing).unwrap_err();
        assert_eq!(error.to_string(), "unknown guest user", "{missing}");
    }
}

#[test]
fn exec_failures_name_the_program() {
    let (mut host, session) = attach(None, &["/no/such/program"]);
    let ServerMessage::Error { message } = read_frame::<_, ServerMessage>(&mut host).unwrap()
    else {
        panic!("expected an error frame");
    };
    assert!(
        message.contains("cannot start /no/such/program"),
        "{message}"
    );
    assert!(session.join().unwrap().is_err());
}

#[test]
fn sessions_start_in_their_working_directory() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().to_str().unwrap();
    let (mut host, session) = attach_in(Some("pwd"), &["/bin/sh", "-c", "pwd"], Some(path));
    assert!(matches!(
        read_frame::<_, ServerMessage>(&mut host).unwrap(),
        ServerMessage::Attached { created: true, .. }
    ));
    let (output, code, _) = until_exit(&mut host);
    assert!(output.contains(path), "{output}");
    assert_eq!(code, Some(0));
    drop(host);
    let _ = session.join().unwrap();
    let missing = format!("{path}/missing");
    let (mut host, session) = attach_in(None, &["/bin/sh"], Some(&missing));
    let ServerMessage::Error { message } = read_frame::<_, ServerMessage>(&mut host).unwrap()
    else {
        panic!("expected an error frame");
    };
    assert!(message.contains("is not a directory"), "{message}");
    assert!(session.join().unwrap().is_err());
}
