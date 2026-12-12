#![allow(unsafe_code)]
use super::{direct_command, pty_command};
use std::{
    os::unix::process::CommandExt,
    process::{Command, Stdio},
};

#[test]
fn termination_after_command_construction_blocks_pty_spawn_and_fallback_exec() {
    const MODE: &str = "FIREMAGE_PRE_EXEC_SHUTDOWN_TEST";
    if let Ok(mode) = std::env::var(MODE) {
        firemage_guest_workload::signals::install().unwrap();
        let receipt = std::env::var("FIREMAGE_PRE_EXEC_RECEIPT").unwrap();
        let command = vec![
            "/bin/sh".into(),
            "-c".into(),
            "printf started > \"$1\"; exit 99".into(),
            "test".into(),
            receipt.clone(),
        ];
        let pair = (mode == "pty").then(|| crate::session::open_pty(24, 80).unwrap());
        let mut process = match &pair {
            Some((_, slave)) => pty_command(&command, slave).unwrap(),
            None => direct_command(&command),
        };
        assert_eq!(unsafe { libc::raise(libc::SIGTERM) }, 0);
        let error = if mode == "pty" {
            match process.spawn() {
                Err(error) => error,
                Ok(mut child) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    panic!("PTY workload started after termination");
                }
            }
        } else {
            process.exec()
        };
        assert_eq!(error.raw_os_error(), Some(libc::ESHUTDOWN));
        assert!(!std::path::Path::new(&receipt).exists());
        return;
    }
    for mode in ["pty", "fallback"] {
        let root = tempfile::tempdir().unwrap();
        let receipt = root.path().join("receipt");
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "main_session::run::tests::termination_after_command_construction_blocks_pty_spawn_and_fallback_exec", "--nocapture"])
            .env(MODE, mode).env("FIREMAGE_PRE_EXEC_RECEIPT", &receipt)
            .stdin(Stdio::null()).spawn().unwrap();
        // The workload exits by itself whether or not the guard holds, so no deadline applies.
        let status = child.wait().unwrap();
        assert!(status.success(), "{mode} guard failed");
        assert!(!receipt.exists(), "{mode} ran after termination");
    }
}
