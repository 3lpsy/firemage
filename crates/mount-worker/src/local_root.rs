use firemage_mount_types::LinkRoot;
use std::{
    fs::{File, OpenOptions},
    io,
    os::{
        fd::AsRawFd,
        unix::{
            ffi::OsStrExt,
            fs::{MetadataExt, OpenOptionsExt},
        },
    },
    path::Path,
};

/// Bind the canonical logical spelling to the same locked inode passed into the sandbox.
pub(crate) fn open(path: &Path, identity: Option<(u64, u64)>) -> io::Result<(File, Vec<u8>)> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path)?;
    let held = file.metadata()?;
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(io::Error::other(
            "mount source is already owned by another coordinator",
        ));
    }
    let held = (held.dev(), held.ino());
    if identity != Some(held) {
        return Err(io::Error::other("mount source identity changed"));
    }
    let canonical = std::fs::canonicalize(path)?;
    let named = std::fs::metadata(&canonical)?;
    if (named.dev(), named.ino()) != held {
        return Err(io::Error::other(
            "mount source changed while resolving its root spelling",
        ));
    }
    let spelling = canonical.as_os_str().as_bytes().to_vec();
    LinkRoot::new(&spelling).map_err(io::Error::other)?;
    Ok((file, spelling))
}

#[cfg(test)]
#[path = "tests/local_root_tests.rs"]
mod tests;
