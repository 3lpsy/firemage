#![allow(unsafe_code)]
use super::process::{ExitStatus, Shell};
use std::os::{
    fd::{AsRawFd, FromRawFd, OwnedFd},
    unix::process::ExitStatusExt,
};

impl Shell {
    /// SIGKILLs every member of the leader's session, then reaps the leader. Runs once; `Drop`
    /// calls it for shells that were never swept. Returns the leader's reaped status.
    pub fn sweep(&mut self) -> Option<ExitStatus> {
        if std::mem::replace(&mut self.swept, true) {
            return None;
        }
        let pid = self.child.id() as i32;
        // Interactive jobs may have their own process group inside this session.
        if let Ok(entries) = std::fs::read_dir("/proc") {
            for entry in entries.flatten() {
                let Some(candidate) = entry
                    .file_name()
                    .to_str()
                    .and_then(|name| name.parse::<i32>().ok())
                else {
                    continue;
                };
                if candidate > 0 {
                    kill_session_member(candidate, pid);
                }
            }
        }
        unsafe {
            libc::kill(-pid, libc::SIGKILL);
        }
        let _ = self.child.kill();
        let status = self.child.wait().ok()?;
        Some(ExitStatus {
            code: status.code(),
            signal: status.signal(),
        })
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        self.sweep();
    }
}

// Pin the task before checking its session so PID reuse cannot redirect the signal.
fn kill_session_member(candidate: libc::pid_t, session: libc::pid_t) {
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, candidate, 0) };
    if fd < 0 {
        return;
    }
    let fd = unsafe { OwnedFd::from_raw_fd(fd as i32) };
    if unsafe { libc::getsid(candidate) } == session {
        unsafe {
            libc::syscall(
                libc::SYS_pidfd_send_signal,
                fd.as_raw_fd(),
                libc::SIGKILL,
                std::ptr::null::<libc::siginfo_t>(),
                0,
            );
        }
    }
}
