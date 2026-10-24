use crate::{
    WorkerHandle,
    control::{self, Command, Reply},
};
use std::os::unix::net::UnixDatagram;
use std::time::Duration;

/// Bound for work a test expects to finish: generous for parallel fsync on slow
/// filesystems, and below the worker's 30 s preemption and socket timeouts.
pub(crate) const SETTLE: Duration = Duration::from_secs(15);

/// A stand-in worker process whose stderr is relayed like a real one.
fn worker(seconds: &str) -> (std::process::Child, firemage_logging::StderrRelay) {
    let mut command = std::process::Command::new("/bin/sleep");
    command.arg(seconds);
    let label = firemage_logging::WorkerLabel {
        kind: "mount",
        id: "test".into(),
    };
    firemage_logging::spawn_relayed(command, label, |mut command| command.spawn()).unwrap()
}

/// The CORE-066 field error: an exit carries its status, and bwrap's 128+N names the signal.
#[test]
fn worker_exits_carry_their_status() {
    use std::os::unix::process::ExitStatusExt;
    let exited = |raw| crate::WorkerExited(std::process::ExitStatus::from_raw(raw)).to_string();
    assert_eq!(exited(3 << 8), "mount worker exited (exit status: 3)");
    assert_eq!(
        exited(137 << 8),
        "mount worker exited (exit status: 137 (sandboxed process killed by signal 9))"
    );
    assert_eq!(exited(9), "mount worker exited (signal: 9 (SIGKILL))");
}

#[test]
fn root_aliases_preserve_private_ancestors_and_host_mounts() {
    if unsafe { libc::geteuid() } != 0 {
        return;
    }
    use std::os::fd::AsRawFd;
    use std::os::unix::{
        fs::{MetadataExt, PermissionsExt},
        process::CommandExt,
    };
    let private = tempfile::Builder::new()
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir()
        .unwrap();
    let directory = private.path().join("state");
    std::fs::create_dir(&directory).unwrap();
    std::fs::write(directory.join("sentinel"), b"private").unwrap();
    let directory = std::fs::File::open(directory).unwrap();
    assert_eq!(
        unsafe { libc::fchown(directory.as_raw_fd(), 65534, 65534) },
        0
    );
    let binary = private.path().join("readlink");
    std::fs::copy("/usr/bin/readlink", &binary).unwrap();
    let executable = std::fs::File::open(binary).unwrap();
    let aliases = crate::launch_aliases::LaunchAliases::prepare(true)
        .unwrap()
        .unwrap();
    let path = aliases.directory.path().to_owned();
    let paths = aliases.paths.clone();
    let directory_fd = unsafe { libc::fcntl(directory.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 10) };
    let executable_fd = unsafe { libc::fcntl(executable.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 10) };
    assert!(directory_fd >= 10 && executable_fd >= 10);
    let mut command = std::process::Command::new(path.join("worker"));
    command.stderr(std::process::Stdio::inherit());
    command.args(["-f", "/proc/self/fd/4", "/proc/self/fd/5"]);
    unsafe {
        command.pre_exec(move || {
            for (source, target) in [(directory_fd, 4), (directory_fd, 5), (executable_fd, 6)] {
                if libc::dup2(source, target) < 0 {
                    return Err(crate::launch_aliases::failure(
                        b"mount alias test: duplicate descriptor failed\n",
                    ));
                }
            }
            crate::launch_aliases::enter(&paths)?;
            if libc::setgroups(0, std::ptr::null()) != 0 {
                return Err(crate::launch_aliases::failure(
                    b"mount alias test: clear groups failed\n",
                ));
            }
            if libc::setgid(65534) != 0 {
                return Err(crate::launch_aliases::failure(
                    b"mount alias test: setgid failed\n",
                ));
            }
            if libc::setuid(65534) != 0 {
                return Err(crate::launch_aliases::failure(
                    b"mount alias test: setuid failed\n",
                ));
            }
            Ok(())
        });
    }
    let result = command.output().unwrap();
    unsafe {
        libc::close(directory_fd);
        libc::close(executable_fd);
    }
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        String::from_utf8(result.stdout).unwrap(),
        format!("{}/state\n{}/source\n", path.display(), path.display())
    );
    assert_eq!(
        std::fs::metadata(private.path()).unwrap().mode() & 0o777,
        0o700
    );
    assert_eq!(std::fs::read_dir(path.join("state")).unwrap().count(), 0);
    assert_eq!(std::fs::metadata(path.join("worker")).unwrap().len(), 0);
    drop(aliases);
    assert!(!path.exists());
}

#[test]
fn late_reply_cannot_acknowledge_a_new_command() {
    let (parent, peer) = UnixDatagram::pair().unwrap();
    parent
        .set_read_timeout(Some(Duration::from_millis(1)))
        .unwrap();
    let (process, relay) = worker("5");
    let mut handle = WorkerHandle {
        socket: parent,
        writer: Some(crate::WorkerCancellation::for_process(process.id()).unwrap()),
        process,
        relay,
        exit: None,
        source_lock: None,
        launch_aliases: None,
        client_socket: None,
        operation_timeout: Duration::from_secs(300),
    };
    let sender = std::thread::spawn(move || {
        let _: (Command, _) = control::receive(&peer).unwrap();
        std::thread::sleep(Duration::from_millis(20));
        let _ = control::send(&peer, &Reply::Done, None);
    });
    assert!(
        handle
            .command_with_timeout(Command::Status, None, Duration::from_millis(2))
            .is_err()
    );
    sender.join().unwrap();
    assert!(!handle.is_alive().unwrap());
    assert!(handle.command(Command::Status, None).is_err());
}

#[test]
fn cancellation_terminates_stalled_command_without_its_mutex() {
    let (socket, peer) = UnixDatagram::pair().unwrap();
    socket
        .set_read_timeout(Some(Duration::from_millis(5)))
        .unwrap();
    let (process, relay) = worker("30");
    let handle = WorkerHandle {
        socket,
        writer: Some(crate::WorkerCancellation::for_process(process.id()).unwrap()),
        process,
        relay,
        exit: None,
        source_lock: None,
        launch_aliases: None,
        client_socket: None,
        operation_timeout: Duration::from_secs(600),
    };
    let cancellation = handle.cancellation().unwrap();
    let shared = std::sync::Arc::new(std::sync::Mutex::new(handle));
    let blocked = shared.clone();
    let command = std::thread::spawn(move || blocked.lock().unwrap().status());
    let _: (Command, _) = control::receive(&peer).unwrap();
    assert!(shared.try_lock().is_err());
    assert!(!cancellation.is_exited().unwrap());
    let start = std::time::Instant::now();
    cancellation.terminate().unwrap();
    assert!(command.join().unwrap().is_err());
    assert!(start.elapsed() < Duration::from_secs(2));
    assert!(!shared.lock().unwrap().is_alive().unwrap());
    assert!(cancellation.is_exited().unwrap());
}

#[test]
fn initialization_requires_a_pidfd_and_rejects_missing_wrong_or_late_descriptors() {
    use std::os::fd::AsRawFd;
    for kind in ["missing", "wrong", "late", "valid"] {
        let (socket, peer) = UnixDatagram::pair().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_millis(20)))
            .unwrap();
        let (process, relay) = worker("30");
        let writer = crate::WorkerCancellation::for_process(process.id()).unwrap();
        let mut handle = WorkerHandle {
            socket,
            process,
            relay,
            exit: None,
            writer: None,
            source_lock: None,
            launch_aliases: None,
            client_socket: None,
            operation_timeout: Duration::from_secs(2),
        };
        let sent = writer.clone();
        let sender = std::thread::spawn(move || {
            let _: (Command, _) = control::receive(&peer).unwrap();
            let wrong = std::fs::File::open("/dev/null").unwrap();
            let fd = match kind {
                "missing" => None,
                "wrong" => Some(wrong.as_raw_fd()),
                _ => Some(sent.as_raw_fd()),
            };
            control::send(&peer, &Reply::Done, fd).unwrap();
        });
        let command = if kind == "late" {
            Command::Status
        } else {
            Command::Initialize {
                pending_ignores: Vec::new(),
                definition: Box::new(
                    serde_json::from_value(serde_json::json!({
                        "name":"identity", "source":{"kind":"remote", "endpoint_id":"source"}
                    }))
                    .unwrap(),
                ),
                local_root: None,
            }
        };
        let result = handle.command(command, None);
        assert_eq!(result.is_ok(), kind == "valid", "{kind}");
        if kind == "valid" {
            assert!(!handle.cancellation().unwrap().is_exited().unwrap());
        } else {
            assert!(handle.cancellation().is_err());
        }
        sender.join().unwrap();
    }
}

#[test]
fn cancellation_pins_descendant_writer_independently_of_launcher_lifetime() {
    use std::{
        io::{BufRead, BufReader},
        process::Stdio,
    };
    let mut launcher = std::process::Command::new("/bin/sh")
        .args(["-c", "sleep 30 & echo $!; read ignored"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(launcher.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let writer = crate::WorkerCancellation::for_process(line.trim().parse().unwrap()).unwrap();
    writer.terminate().unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while !writer.is_exited().unwrap() {
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        launcher.try_wait().unwrap().is_none(),
        "writer pidfd must not target launcher"
    );
    launcher.kill().unwrap();
    launcher.wait().unwrap();
}

#[test]
fn writer_identity_does_not_reuse_reserved_setup_descriptors() {
    let writer = crate::WorkerCancellation::for_process(std::process::id()).unwrap();
    assert!(writer.as_raw_fd() >= 10);
}

#[path = "tests/launch_tests.rs"]
mod launch_tests;

#[path = "tests/diagnostics_tests.rs"]
mod diagnostics_tests;

#[path = "tests/security_tests.rs"]
mod security_tests;

#[path = "tests/watcher_tests.rs"]
mod watcher_tests;
