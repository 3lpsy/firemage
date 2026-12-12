#![allow(unsafe_code)]
use crate::error::{Failure, Outcome};
use std::os::unix::process::CommandExt;
use std::process::Command;
use std::thread::sleep;
use std::time::{Duration, Instant};

/// Makes the child a session and process group leader, so its whole tree is found and stopped.
pub fn own_session(command: &mut Command) -> &mut Command {
    // SAFETY: setsid is async-signal-safe and runs between fork and exec.
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        })
    }
}

/// Runs a short host command to completion within `timeout`, killing it when it overruns.
pub fn run_bounded(command: &mut Command, timeout: Duration) -> Outcome<()> {
    let mut child = command.spawn()?;
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(status) = child.try_wait()? {
            if !status.success() {
                return Err(Failure::failed(format!("{command:?} failed: {status}")));
            }
            return Ok(());
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Failure::timeout(format!(
                "{command:?} exceeded {timeout:?}"
            )));
        }
        sleep(Duration::from_millis(20));
    }
}

/// Joins a thread within `timeout`; a thread that never finishes is reported, not awaited.
pub fn join_within<T>(
    handle: std::thread::JoinHandle<T>,
    timeout: Duration,
    what: &str,
) -> Outcome<T> {
    let deadline = Instant::now() + timeout;
    while !handle.is_finished() {
        if Instant::now() >= deadline {
            return Err(Failure::failed(format!(
                "{what} did not stop within {timeout:?}"
            )));
        }
        sleep(Duration::from_millis(10));
    }
    handle
        .join()
        .map_err(|_| Failure::failed(format!("{what} panicked")))
}
