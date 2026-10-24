use std::{
    collections::BTreeSet,
    fs,
    io::{self, Read},
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    time::Instant,
};

pub(super) const GROUP: &str = "/sys/fs/cgroup/firemage-workload";
const MEMBERSHIP: &str = "/firemage-workload";
pub(super) type Signaled = BTreeSet<(i32, u64)>;

fn bounded(path: &str) -> io::Result<String> {
    let mut text = String::new();
    fs::File::open(path)?
        .take(65_537)
        .read_to_string(&mut text)?;
    if text.len() > 65_536 {
        return Err(io::Error::other("shutdown process record exceeds limit"));
    }
    Ok(text)
}

fn is_member(value: &str) -> bool {
    value.lines().any(|line| {
        line.strip_prefix("0::").is_some_and(|path| {
            path == MEMBERSHIP
                || path
                    .strip_prefix(MEMBERSHIP)
                    .is_some_and(|rest| rest.starts_with('/'))
        })
    })
}

fn identity(pid: i32) -> io::Result<Option<(i32, u64)>> {
    if !is_member(&bounded(&format!("/proc/{pid}/cgroup"))?) {
        return Ok(None);
    }
    let stat = bounded(&format!("/proc/{pid}/stat"))?;
    let start = stat
        .rsplit_once(") ")
        .and_then(|(_, fields)| fields.split_whitespace().nth(19))
        .and_then(|value| value.parse::<u64>().ok())
        .ok_or_else(|| io::Error::other("invalid shutdown process identity"))?;
    Ok(Some((pid, start)))
}

// Snapshot before the first TERM: cleanup commands started by a handler retain their grace.
pub(super) fn snapshot(deadline: Instant) -> io::Result<Signaled> {
    let mut members = Signaled::new();
    for (index, entry) in fs::read_dir("/proc")?.enumerate() {
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "shutdown task discovery timed out",
            ));
        }
        if index >= 65_536 {
            return Err(io::Error::other("shutdown process scan exceeds limit"));
        }
        let entry = entry?;
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<i32>().ok())
            .filter(|pid| *pid > 1)
        else {
            continue;
        };
        match identity(pid) {
            Ok(Some(identity)) => {
                if members.len() >= 4096 {
                    return Err(io::Error::other("shutdown task limit reached"));
                }
                members.insert(identity);
            }
            Ok(None) => {}
            Err(error)
                if error.kind() == io::ErrorKind::NotFound
                    || error.raw_os_error() == Some(libc::ESRCH) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(members)
}

// Pin before checking identity/membership so PID reuse cannot redirect a signal.
pub(super) fn signal(signal: i32, members: &Signaled, deadline: Instant) -> io::Result<()> {
    for &(pid, start) in members {
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "shutdown signaling timed out",
            ));
        }
        let raw = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
        if raw < 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() == Some(libc::ESRCH) {
                continue;
            }
            return Err(error);
        }
        let fd = unsafe { OwnedFd::from_raw_fd(raw as i32) };
        let result = (|| {
            if identity(pid)? != Some((pid, start)) {
                return Ok(());
            }
            if unsafe {
                libc::syscall(
                    libc::SYS_pidfd_send_signal,
                    fd.as_raw_fd(),
                    signal,
                    std::ptr::null::<libc::siginfo_t>(),
                    0,
                )
            } != 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        })();
        match result {
            Err(error)
                if error.kind() == io::ErrorKind::NotFound
                    || error.raw_os_error() == Some(libc::ESRCH) => {}
            other => other?,
        }
    }
    Ok(())
}

pub(super) fn is_empty() -> io::Result<bool> {
    Ok(bounded(&format!("{GROUP}/cgroup.events"))?
        .lines()
        .any(|line| line == "populated 0"))
}

pub(super) fn freeze() -> io::Result<()> {
    fs::write(format!("{GROUP}/cgroup.freeze"), b"1")
}

pub(super) fn is_frozen() -> io::Result<bool> {
    Ok(bounded(&format!("{GROUP}/cgroup.events"))?
        .lines()
        .any(|line| line == "frozen 1"))
}

pub(super) fn kill() -> io::Result<()> {
    fs::write(format!("{GROUP}/cgroup.kill"), b"1")
}

#[cfg(test)]
#[path = "tests/shutdown_tasks_tests.rs"]
mod tests;
