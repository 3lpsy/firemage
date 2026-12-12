#![allow(unsafe_code)]
use std::{
    collections::BTreeSet,
    io::{self, Read},
    os::fd::AsRawFd,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

pub(crate) fn resolve(executable: &Path) -> io::Result<BTreeSet<String>> {
    let child = Command::new("/usr/bin/ldd")
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .arg(executable)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut process = crate::WorkerProcess { child, relay: None };
    let mut output = process
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("missing library output"))?;
    let fd = output.as_raw_fd();
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return Err(io::Error::last_os_error());
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut bytes = Vec::new();
    loop {
        let mut chunk = [0u8; 4096];
        match output.read(&mut chunk) {
            Ok(0) => {}
            Ok(count) => {
                bytes.extend_from_slice(&chunk[..count]);
                if bytes.len() > 65536 {
                    return Err(io::Error::other("protocol library list exceeds its limit"));
                }
            }
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) => {}
            Err(error) => return Err(error),
        }
        if let Some(status) = process.try_wait()? {
            output.read_to_end(&mut bytes)?;
            if !status.success() || bytes.len() > 65536 {
                return Err(io::Error::other("cannot resolve protocol worker libraries"));
            }
            return Ok(String::from_utf8_lossy(&bytes)
                .split_whitespace()
                .filter(|s| s.starts_with('/'))
                .map(str::to_owned)
                .collect());
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "protocol library lookup exceeded 5 seconds",
            ));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}
