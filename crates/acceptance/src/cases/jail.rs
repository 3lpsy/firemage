//! What the jailer must have done to a running VMM: one identity of the reserved range with no
//! capabilities, no-new-privileges and seccomp on every thread, its own root (not the host's),
//! and the session cgroup's memory, swap, pids and CPU limits.
#![allow(unsafe_code)]

use super::run::ensure;
use firemage_test_host::session::Session;
use std::{
    collections::BTreeMap,
    os::unix::{fs::MetadataExt, net::UnixStream},
    path::{Path, PathBuf},
};

/// Checks the VMM behind `socket`, which must belong to `vm` with `memory_mib` of guest memory.
pub fn ensure_jailed(
    session: &Session<'_>,
    vm: &str,
    socket: &Path,
    memory_mib: u64,
) -> anyhow::Result<()> {
    let process = PathBuf::from(format!("/proc/{}", peer_pid(socket)?));
    let status = fields(&process.join("status"))?;
    let ids = session.slot.ids;
    let first = |name: &str| {
        status
            .get(name)
            .and_then(|value| value.split_whitespace().next())
    };
    let uid: u32 = first("Uid").unwrap_or_default().parse()?;
    ensure((ids.base..ids.base + ids.count).contains(&uid), || {
        format!("the VMM runs as uid {uid}, outside the reserved range")
    })?;
    ensure(
        first("Gid") == Some(uid.to_string().as_str())
            && first("CapEff").and_then(|caps| u64::from_str_radix(caps, 16).ok()) == Some(0),
        || format!("the VMM keeps a foreign group or capabilities: {status:?}"),
    )?;
    for thread in std::fs::read_dir(process.join("task"))?.flatten() {
        let thread = fields(&thread.path().join("status"))?;
        ensure(
            thread.get("NoNewPrivs").map(String::as_str) == Some("1")
                && thread.get("Seccomp").map(String::as_str) == Some("2"),
            || format!("a VMM thread runs without no-new-privileges or seccomp: {thread:?}"),
        )?;
    }
    let jail = session
        .data
        .join("jailer/firecracker")
        .join(vm)
        .join("root");
    let (actual, expected) = (
        std::fs::metadata(process.join("root"))?,
        std::fs::metadata(&jail)?,
    );
    ensure(
        (actual.dev(), actual.ino()) == (expected.dev(), expected.ino()),
        || format!("the VMM's root is not {}", jail.display()),
    )?;
    for host_path in ["root/etc/shadow", "root/var/lib/firemage"] {
        ensure(!process.join(host_path).exists(), || {
            format!("the VMM sees {host_path}")
        })?;
    }
    cgroup(session, &process, memory_mib)
}

// The session's jailer cgroup caps memory at the guest's plus 256 MiB, with no swap.
fn cgroup(session: &Session<'_>, process: &Path, memory_mib: u64) -> anyhow::Result<()> {
    let membership = std::fs::read_to_string(process.join("cgroup"))?;
    let path = membership.trim().trim_start_matches("0::");
    ensure(
        path.starts_with(&format!("/{}/", session.cgroup_parent)),
        || {
            format!(
                "the VMM's cgroup {path} is outside {}",
                session.cgroup_parent
            )
        },
    )?;
    let group = Path::new("/sys/fs/cgroup").join(path.trim_start_matches('/'));
    let read =
        |name: &str| std::fs::read_to_string(group.join(name)).map(|value| value.trim().to_owned());
    let (memory, swap, pids, cpu) = (
        read("memory.max")?,
        read("memory.swap.max")?,
        read("pids.max")?,
        read("cpu.max")?,
    );
    let quota: Vec<&str> = cpu.split_whitespace().collect();
    ensure(
        memory == ((memory_mib + 256) * 1024 * 1024).to_string()
            && swap == "0"
            && pids == "128"
            && quota.len() == 2
            && quota[0] == quota[1],
        || format!("VMM cgroup limits: memory {memory}, swap {swap}, pids {pids}, cpu {cpu}"),
    )
}

fn fields(path: &Path) -> anyhow::Result<BTreeMap<String, String>> {
    Ok(std::fs::read_to_string(path)?
        .lines()
        .filter_map(|line| line.split_once(':'))
        .map(|(key, value)| (key.to_owned(), value.trim().to_owned()))
        .collect())
}

pub fn peer_pid(socket: &Path) -> anyhow::Result<libc::pid_t> {
    Ok(peer_credentials(socket)?.pid)
}

/// Returns the peer process UID reported by `SO_PEERCRED` on `socket`.
pub fn peer_uid(socket: &Path) -> anyhow::Result<u32> {
    Ok(peer_credentials(socket)?.uid)
}

fn peer_credentials(socket: &Path) -> anyhow::Result<libc::ucred> {
    use std::os::fd::AsRawFd;
    let stream = UnixStream::connect(socket)?;
    let mut credentials = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut length = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: SO_PEERCRED fills one ucred of the given length on a connected Unix socket.
    let result = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut credentials as *mut libc::ucred).cast(),
            &mut length,
        )
    };
    anyhow::ensure!(
        result == 0,
        "SO_PEERCRED: {}",
        std::io::Error::last_os_error()
    );
    Ok(credentials)
}
