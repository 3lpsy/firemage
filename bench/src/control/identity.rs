#![allow(unsafe_code)]
use crate::error::{Failure, Outcome};
use std::fs;
use std::os::unix::fs::lchown;
use std::path::Path;
use std::process::Command;

/// The unprivileged identity every probe runs as; nothing on the host may own it.
pub const SESSION_UID: u32 = 1_900_000_000;

pub fn is_root() -> bool {
    // SAFETY: geteuid has no preconditions.
    unsafe { libc::geteuid() == 0 }
}

/// Gives a tree to the session identity without following links.
pub fn chown_tree(root: &Path, uid: u32) -> Outcome<()> {
    lchown(root, Some(uid), Some(uid))?;
    let metadata = fs::symlink_metadata(root)?;
    if metadata.is_dir() {
        for entry in fs::read_dir(root)? {
            chown_tree(&entry?.path(), uid)?;
        }
    }
    Ok(())
}

/// Runs a command as the session identity with no supplementary groups.
pub fn as_session(command: &mut Command) -> &mut Command {
    use std::os::unix::process::CommandExt;
    // std clears supplementary groups when a root parent sets the uid.
    command.uid(SESSION_UID).gid(SESSION_UID)
}

/// Refuses a host where the session identity or a subordinate range already claims it.
pub fn ensure_identity_free() -> Outcome<()> {
    for (path, field) in [("/etc/passwd", 2), ("/etc/group", 2)] {
        let text = fs::read_to_string(path).unwrap_or_default();
        if text.lines().any(|line| {
            line.split(':')
                .nth(field)
                .and_then(|id| id.parse::<u32>().ok())
                == Some(SESSION_UID)
        }) {
            return Err(Failure::failed("benchmark session identity is occupied"));
        }
    }
    for path in ["/etc/subuid", "/etc/subgid"] {
        for line in fs::read_to_string(path).unwrap_or_default().lines() {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut fields = line.rsplitn(3, ':');
            let count = fields.next().and_then(|value| value.parse::<u64>().ok());
            let start = fields.next().and_then(|value| value.parse::<u64>().ok());
            let (Some(start), Some(count)) = (start, count) else {
                return Err(Failure::failed("malformed subordinate identity range"));
            };
            if start <= u64::from(SESSION_UID) && u64::from(SESSION_UID) < start + count {
                return Err(Failure::failed(
                    "benchmark session identity overlaps a subordinate identity range",
                ));
            }
        }
    }
    Ok(())
}
