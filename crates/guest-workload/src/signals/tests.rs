#![allow(unsafe_code)]
use super::*;
use std::{
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[test]
fn shutdown_interrupts_readiness_and_keeps_first_signal_without_touching_the_test_runner() {
    const CHILD: &str = "FIREMAGE_SHUTDOWN_SIGNAL_TEST";
    if let Ok(mode) = std::env::var(CHILD) {
        install().unwrap();
        if mode == "before" {
            assert_eq!(unsafe { libc::raise(libc::SIGINT) }, 0);
        }
        let mut calls = 0;
        assert!(!await_ready(|| {
            calls += 1;
            assert_eq!(unsafe { libc::raise(libc::SIGINT) }, 0);
            assert_eq!(unsafe { libc::raise(libc::SIGTERM) }, 0);
            false
        }));
        assert_eq!(requested(), Some(libc::SIGINT));
        assert_eq!(calls, usize::from(mode != "before"));
        return;
    }
    for mode in ["before", "during"] {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "signals::tests::shutdown_interrupts_readiness_and_keeps_first_signal_without_touching_the_test_runner"])
            .env(CHILD, mode).stdin(Stdio::null()).spawn().unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            if Instant::now() >= deadline {
                child.kill().unwrap();
                child.wait().unwrap();
                panic!("shutdown readiness signal was lost");
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        assert!(status.success(), "{mode}: {status}");
    }
}
