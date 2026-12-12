#![allow(unsafe_code)]
use super::*;
use crate::{
    describe_exit,
    relay::{
        reader::{MAX_LINE, read_lines},
        spawn_relayed,
    },
};
use firemage_vm_log_layer::VmLogSource;
use std::{os::unix::process::CommandExt, process::Command};

fn spawn(command: Command) -> std::io::Result<(std::process::Child, StderrRelay)> {
    spawn_relayed(command, label(), |mut command| command.spawn())
}

fn label() -> WorkerLabel {
    WorkerLabel {
        kind: "test",
        id: "worker-1".into(),
    }
}

#[test]
fn lines_keep_their_level_and_foreign_output_is_a_warning() {
    let line = |raw: &[u8], previous| classify(raw, previous).unwrap();
    assert_eq!(
        line(b" INFO firemage_mount_worker::service: synced", None),
        Line {
            level: Level::INFO,
            text: "firemage_mount_worker::service: synced".into()
        }
    );
    assert_eq!(line(b"ERROR x: failed\r", None).level, Level::ERROR);
    assert_eq!(
        line(b"  continued detail", Some(Level::ERROR)).level,
        Level::ERROR
    );
    let foreign = line(b"Error: dbus-daemon refused", Some(Level::INFO));
    assert_eq!(
        (foreign.level, foreign.text.as_str()),
        (Level::WARN, "Error: dbus-daemon refused")
    );
    let control = line(b"WARN x: a\x1b[31mb\x07\xe2\x80\xa8", None);
    assert!(
        !control.text.contains(['\x1b', '\x07', '\u{2028}']),
        "{control:?}"
    );
    assert!(classify(b"   \t", None).is_none());
    // A worker's panic and fatal lines lead with their level so they relay at error.
    let panic = crate::stderr::line(crate::stderr::Mode::Worker, Level::ERROR, "panic at x");
    assert_eq!(line(panic.as_bytes(), None).level, Level::ERROR);
}

#[test]
fn oversized_lines_are_cut_in_bounded_memory() {
    let source = std::io::repeat(b'a')
        .take(10 << 20)
        .chain(&b"\nnext\npartial"[..]);
    let mut lines = Vec::new();
    read_lines(source, |line| lines.push(line.len()));
    assert_eq!(lines, vec![MAX_LINE, 4, 7]);
}

#[test]
fn the_rate_limit_counts_what_it_drops() {
    let start = Instant::now();
    let mut limiter = Limiter::new(start);
    assert!((0..200).all(|_| limiter.is_allowed(start, 80)));
    assert!(!limiter.is_allowed(start, 80) && !limiter.is_allowed(start, 80));
    assert_eq!(limiter.take_dropped(), 2);
    assert_eq!(limiter.take_dropped(), 0);
    let later = start + Duration::from_secs(1);
    assert_eq!(
        (0..60).filter(|_| limiter.is_allowed(later, 80)).count(),
        50
    );
    // Maximum-length lines cost 17 tokens each: a few a second, about 12 KiB.
    let mut limiter = Limiter::new(start);
    let burst = (0..20)
        .filter(|_| limiter.is_allowed(start, MAX_LINE))
        .count();
    assert_eq!(burst, 11);
    let later = start + Duration::from_secs(1);
    assert_eq!(
        (0..20)
            .filter(|_| limiter.is_allowed(later, MAX_LINE))
            .count(),
        3
    );
}

#[test]
fn worker_secrets_and_controls_never_reach_the_tail() {
    const SENTINEL: &str = "sentinel-0123456789abcdef";
    let mut command = Command::new("/bin/sh");
    command.args([
        "-c",
        &format!(
            "printf 'ERROR x: GET https://h.test/d?sig={SENTINEL} Bearer {SENTINEL}\\033[2J\\r{{\\n' >&2"
        ),
    ]);
    let (mut child, relay) = spawn(command).unwrap();
    child.wait().unwrap();
    let tail = relay.finish(Duration::from_secs(5));
    assert_eq!(tail.len(), 1, "{tail:?}");
    assert!(!tail[0].contains(SENTINEL), "{tail:?}");
    assert!(!tail[0].contains(['\x1b', '\r']), "{tail:?}");
}

#[test]
fn a_dead_child_leaves_its_status_and_last_lines() {
    let mut command = Command::new("/bin/sh");
    command.args(["-c", "echo boom >&2; exit 3"]);
    let (mut child, relay) = spawn(command).unwrap();
    let status = child.wait().unwrap();
    assert_eq!(describe_exit(&status), "exit status: 3");
    assert_eq!(
        relay.finish(Duration::from_secs(5)),
        vec!["boom".to_owned()]
    );
    let mut killed = Command::new("/bin/sh");
    killed.args(["-c", "exit 137"]);
    let (mut child, _relay) = spawn(killed).unwrap();
    let status = child.wait().unwrap();
    assert_eq!(
        describe_exit(&status),
        "exit status: 137 (sandboxed process killed by signal 9)"
    );
}

#[test]
fn a_failed_spawn_keeps_the_pre_exec_stage() {
    let mut command = Command::new("/bin/true");
    unsafe {
        command.pre_exec(|| {
            let message = b"mount worker: drop host uid failed\n";
            libc::write(2, message.as_ptr().cast(), message.len());
            Err(std::io::Error::from_raw_os_error(libc::EPERM))
        });
    }
    let error = spawn(command).err().unwrap();
    assert!(
        error.to_string().contains("drop host uid failed"),
        "{error}"
    );
}

#[test]
fn unexpected_exits_log_status_and_tail_and_requested_stops_stay_quiet() {
    let mut command = Command::new("/bin/sh");
    command.args(["-c", "echo ' ERROR worker: disk full' >&2; exit 137"]);
    let (mut child, relay) = spawn(command).unwrap();
    let status = child.wait().unwrap();
    let (guard, captured) = crate::capture::capture(Level::INFO);
    relay.report_exit_blocking(Some(status), false);
    relay.report_exit_blocking(Some(status), true);
    drop(guard);
    let text = captured.text();
    assert_eq!(text.matches("worker exited").count(), 1, "{text}");
    for expected in [" WARN ", "worker=\"test\"", "signal 9", "worker: disk full"] {
        assert!(text.contains(expected), "{expected}: {text}");
    }
    assert!(!text.contains("worker stopped"), "{text}");
}

#[tokio::test]
async fn async_waiters_get_the_tail_after_exit() {
    let mut command = Command::new("/bin/sh");
    command.args(["-c", "echo first >&2; echo ' WARN x: last' >&2"]);
    let (mut child, relay) = spawn(command).unwrap();
    let tail = relay.finished(Duration::from_secs(5)).await;
    assert_eq!(tail, vec!["first".to_owned(), "x: last".to_owned()]);
    child.wait().unwrap();
}

#[test]
fn bound_workers_reach_their_vms_logs() {
    const VM_A: &str = "0a1b2c3d-0000-4000-8000-00000000000a";
    const VM_B: &str = "0a1b2c3d-0000-4000-8000-00000000000b";
    let (_guard, recorded) = firemage_vm_log_layer::testing::record();
    let line = Line {
        level: Level::WARN,
        text: "firemage_mount_worker::health: backend slow".into(),
    };
    emit(&label(), &line);
    let binding = crate::WorkerVms::bind("test", "worker-1", VmLogSource::Mount, [VM_A, VM_B]);
    emit(&label(), &line);
    log_exit(&label(), None, &[], false);
    binding.set([VM_B]);
    emit(&label(), &line);
    drop(binding);
    emit(&label(), &line);
    let relayed = (VmLogSource::Mount, line.text.clone());
    let exited = (VmLogSource::Mount, "worker exited".to_owned());
    assert_eq!(recorded.for_vm(VM_A), vec![relayed.clone(), exited.clone()]);
    assert_eq!(
        recorded.for_vm(VM_B),
        vec![relayed.clone(), exited, relayed]
    );
}
