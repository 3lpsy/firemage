#![allow(unsafe_code)]
use super::super::run::{Options, run};
use std::{
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[test]
fn term_preserves_pty_cleanup_and_pending_termination_prevents_spawn() {
    const MODE: &str = "FIREMAGE_PTY_SHUTDOWN_TEST";
    if let Ok(mode) = std::env::var(MODE) {
        firemage_guest_workload::signals::install().unwrap();
        let root =
            std::path::PathBuf::from(std::env::var_os("FIREMAGE_PTY_SHUTDOWN_ROOT").unwrap());
        if mode == "before" {
            assert_eq!(unsafe { libc::raise(libc::SIGTERM) }, 0);
        }
        let command = vec!["/bin/sh".into(), "-c".into(),
            "trap 'sleep .1; printf finished > \"$RECEIPT\"; exit 7' TERM; printf ready > \"$READY\"; while :; do sleep .1 & wait \"$!\"; done".into()];
        let code = run(
            &command,
            &Options {
                socket: root.join("absent.sock"),
                connect_window: Duration::ZERO,
                done_wait: Duration::from_secs(1),
                output: None,
                peer_uid: unsafe { libc::geteuid() },
            },
        )
        .unwrap();
        assert_eq!(code, if mode == "before" { 143 } else { 7 });
        return;
    }
    for mode in ["before", "active"] {
        let root = tempfile::tempdir().unwrap();
        let ready = root.path().join("ready");
        let receipt = root.path().join("receipt");
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "main_session::tests::shutdown::term_preserves_pty_cleanup_and_pending_termination_prevents_spawn", "--nocapture"])
            .env(MODE, mode).env("FIREMAGE_PTY_SHUTDOWN_ROOT", root.path())
            .env("READY", &ready).env("RECEIPT", &receipt).stdin(Stdio::null()).spawn().unwrap();
        // A hang guard at the crate's usual 10 s: a broken relay leaves the workload looping.
        let deadline = Instant::now() + Duration::from_secs(10);
        if mode == "active" {
            while !ready.exists() && Instant::now() < deadline {
                if child.try_wait().unwrap().is_some() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            if ready.exists() {
                assert_eq!(unsafe { libc::kill(child.id() as i32, libc::SIGTERM) }, 0);
            }
        }
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break Some(status);
            }
            if Instant::now() >= deadline {
                child.kill().unwrap();
                child.wait().unwrap();
                break None;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        assert!(
            status.is_some_and(|status| status.success()),
            "relay failed: {mode}"
        );
        if mode == "active" {
            assert_eq!(std::fs::read(receipt).unwrap(), b"finished");
        } else {
            assert!(
                !ready.exists() && !receipt.exists(),
                "started after termination"
            );
        }
    }
}
