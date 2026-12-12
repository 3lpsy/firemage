#![allow(unsafe_code)]
use super::{StderrRelay, WorkerLabel};
use std::{
    fs::File,
    io,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    process::{Child, Command, Stdio},
};

/// Spawns `command` through `spawn` with stderr relayed under `label`. `spawn` consumes the
/// command, so the parent's write end closes and the relay sees EOF when the child exits. A
/// spawn that fails before exec keeps what the child wrote (a `pre_exec` stage) in the error.
pub fn spawn_relayed(
    mut command: Command,
    label: WorkerLabel,
    spawn: impl FnOnce(Command) -> io::Result<Child>,
) -> io::Result<(Child, StderrRelay)> {
    let (read, write) = pipe()?;
    command.stderr(Stdio::from(write));
    let mut child = spawn(command).map_err(|error| with_stage(error, &read))?;
    match StderrRelay::spawn(File::from(read), label) {
        Ok(relay) => Ok((child, relay)),
        Err(error) => {
            let _ = child.kill();
            let _ = child.wait();
            Err(error)
        }
    }
}

fn pipe() -> io::Result<(OwnedFd, OwnedFd)> {
    let mut fds = [0; 2];
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) })
}

/// `error` with the last lines the failed child left on the pipe, read without blocking.
fn with_stage(error: io::Error, read: &OwnedFd) -> io::Error {
    let fd = read.as_raw_fd();
    let mut bytes = [0u8; 4096];
    let count = unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL);
        if flags < 0 || libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) < 0 {
            return error;
        }
        libc::read(fd, bytes.as_mut_ptr().cast(), bytes.len())
    };
    let Ok(count) = usize::try_from(count) else {
        return error;
    };
    let lines = crate::last_lines(&String::from_utf8_lossy(&bytes[..count]), 2);
    if lines.is_empty() {
        return error;
    }
    io::Error::new(error.kind(), format!("{error}: {}", lines.join("; ")))
}
