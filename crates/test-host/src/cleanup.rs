//! Verified disposal: Firemage's own ownership-checked `direct dispose`, the cgroups the
//! session's jails and workers used, and a scan for anything that outlived its owner.

use crate::{
    host::{Host, IdRange},
    session::Session,
};
use anyhow::{Context, bail};
use std::{
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    time::Duration,
};

/// `firemage direct -d DATA <runtime flags> dispose --yes --force`, logged beside the session.
pub fn dispose(session: &Session<'_>) -> anyhow::Result<()> {
    let mut command = session.command();
    command
        .arg("direct")
        .arg("--data-dir")
        .arg(&session.data)
        .args(session.runtime_arguments())
        .args(["dispose", "--yes", "--force"]);
    let output = crate::process::output_through_stop(&mut command, Duration::from_secs(450))?;
    let mut log = output.stdout.clone();
    log.extend_from_slice(&output.stderr);
    std::fs::write(session.directory.join("dispose.log"), &log)?;
    crate::process::ensure_success("firemage direct dispose", &output)
}

/// Kills what remains under `/sys/fs/cgroup/<parent>`, deepest first, and removes it.
pub fn remove_cgroup(parent: &str) -> anyhow::Result<()> {
    let directory = Path::new("/sys/fs/cgroup").join(parent);
    if !directory.exists() {
        return Ok(());
    }
    for _ in 0..50 {
        let _ = std::fs::write(directory.join("cgroup.kill"), "1");
        if remove_tree(&directory).is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    bail!("cgroup {parent} remains")
}

fn remove_tree(directory: &Path) -> std::io::Result<()> {
    for child in std::fs::read_dir(directory)?.flatten() {
        if child.file_type().is_ok_and(|kind| kind.is_dir()) {
            remove_tree(&child.path())?;
        }
    }
    std::fs::remove_dir(directory)
}

/// What a case left behind: live processes of the reserved identity range or rooted in the host's
/// state, mounts under it, and the harness's dummy links (named with `link_prefix`). A scan that
/// cannot read `/proc` reports that instead of passing.
pub fn leftovers(host: &Host, link_prefix: &str) -> Vec<String> {
    leftovers_for(&host.root, host.ids, Some(link_prefix))
}

/// Scoped leftover scan for one session or sub-directory, its identity slice, and optional links.
pub fn leftovers_for(root: &Path, ids: IdRange, link_prefix: Option<&str>) -> Vec<String> {
    let mut found = Vec::new();
    let processes = match std::fs::read_dir("/proc") {
        Ok(processes) => processes,
        Err(error) => return vec![format!("process scan failed: {error}")],
    };
    let uid_range = ids.base..ids.base.saturating_add(ids.count);
    for entry in processes {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                found.push(format!("process scan failed: {error}"));
                continue;
            }
        };
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<u32>().ok())
        else {
            continue;
        };
        let uid = entry.metadata().map(|metadata| metadata.uid()).unwrap_or(0);
        let inside = |link: &str| {
            std::fs::read_link(entry.path().join(link)).is_ok_and(|path| path.starts_with(root))
        };
        let is_matched = uid_range.contains(&uid) || inside("cwd") || inside("root");
        if is_matched && !is_exited(pid) {
            found.push(format!("process {pid} ({}, uid {uid})", describe(pid)));
        }
    }
    match mounts_under(root) {
        Ok(mounts) => found.extend(
            mounts
                .iter()
                .map(|mount| format!("mount {}", mount.display())),
        ),
        Err(error) => found.push(format!("mount scan failed: {error}")),
    }
    if let Some(link_prefix) = link_prefix {
        let links = std::fs::read_dir("/sys/class/net")
            .into_iter()
            .flatten()
            .flatten();
        found.extend(
            links
                .filter_map(|link| link.file_name().into_string().ok())
                .filter(|name| name.starts_with(link_prefix))
                .map(|name| format!("link {name}")),
        );
    }
    found
}

/// Whether `pid` is gone or every one of its threads reads as exited; anything unreadable counts
/// as live. A daemonized jailer's VMM and the workers' bwrap are reparented to the guest job's
/// subreaper, which may leave them as zombies.
pub(crate) fn is_exited(pid: u32) -> bool {
    let tasks = match std::fs::read_dir(format!("/proc/{pid}/task")) {
        Ok(tasks) => tasks,
        Err(error) => return is_gone(&error),
    };
    let mut threads = 0;
    for task in tasks {
        let Ok(task) = task else { return false };
        let state = match std::fs::read(task.path().join("stat")) {
            Ok(bytes) => stat_fields(&String::from_utf8_lossy(&bytes)).map(|(_, state, _)| state),
            Err(error) if is_gone(&error) => continue,
            Err(_) => return false,
        };
        if !state.is_some_and(|state| is_exited_state(&state)) {
            return false;
        }
        threads += 1;
    }
    threads > 0 || !Path::new(&format!("/proc/{pid}")).exists()
}

fn is_gone(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::NotFound || error.raw_os_error() == Some(libc::ESRCH)
}

/// `Z` (zombie) and `X` (dead) are the states of a thread that holds nothing but its pid.
pub(crate) fn is_exited_state(state: &str) -> bool {
    matches!(state, "Z" | "X")
}

/// `comm state, parent PPID comm` from `/proc/PID/stat`, so a leftover names what survived.
fn describe(pid: u32) -> String {
    let stat = |pid: u32| {
        let bytes = std::fs::read(format!("/proc/{pid}/stat")).ok()?;
        stat_fields(&String::from_utf8_lossy(&bytes))
    };
    let Some((comm, state, parent)) = stat(pid) else {
        return "gone".into();
    };
    let parent_comm = stat(parent).map_or_else(|| "?".into(), |(comm, ..)| comm);
    format!("{comm} {state}, parent {parent} {parent_comm}")
}

/// The command name, state and parent of a `/proc/PID/stat` line; the name may hold `) `.
pub(crate) fn stat_fields(text: &str) -> Option<(String, String, u32)> {
    let (head, tail) = text.rsplit_once(") ")?;
    let comm = head.split_once(" (")?.1.to_owned();
    let mut fields = tail.split_whitespace();
    let state = fields.next()?.to_owned();
    let parent = fields.next()?.parse().ok()?;
    Some((comm, state, parent))
}

/// Mount points at or below `root`, from this mount namespace's mountinfo.
pub fn mounts_under(root: &Path) -> std::io::Result<Vec<PathBuf>> {
    Ok(std::fs::read_to_string("/proc/self/mountinfo")?
        .lines()
        .filter_map(|line| line.split_whitespace().nth(4))
        .map(PathBuf::from)
        .filter(|mount| mount.starts_with(root))
        .collect())
}

/// Removes the host's state unless something is still mounted below it.
pub fn remove_state(root: &Path) -> anyhow::Result<()> {
    let mounts = mounts_under(root).context("read mountinfo before removing state")?;
    if !mounts.is_empty() {
        bail!("mounts remain under {}: {mounts:?}", root.display());
    }
    std::fs::remove_dir_all(root).with_context(|| format!("remove {}", root.display()))
}
