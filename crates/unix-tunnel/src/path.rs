#![allow(unsafe_code)]
use anyhow::{Result, ensure};
use std::{
    ffi::CString,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::ffi::OsStrExt,
    },
    path::Path,
};

pub(crate) fn ensure_syntax(path: &Path) -> Result<()> {
    let bytes = path.as_os_str().as_bytes();
    ensure!(
        path.is_absolute()
            && bytes.len() <= 4096
            && !bytes.iter().any(u8::is_ascii_control)
            && bytes
                .split(|b| *b == b'/')
                .skip(1)
                .all(|p| !p.is_empty() && p != b"." && p != b".."),
        "Unix socket grant requires an absolute path without traversal"
    );
    Ok(())
}

pub(crate) fn open(parent: i32, name: &std::ffi::CStr, flags: i32) -> std::io::Result<OwnedFd> {
    let fd = unsafe {
        libc::openat(
            parent,
            name.as_ptr(),
            flags | libc::O_CLOEXEC | libc::O_NOFOLLOW,
        )
    };
    if fd < 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(unsafe { OwnedFd::from_raw_fd(fd) })
    }
}
pub(crate) fn metadata(fd: &OwnedFd) -> std::io::Result<libc::stat> {
    let mut value = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(fd.as_raw_fd(), &mut value) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(value)
}
fn ensure_directory(fd: &OwnedFd, peer_uid: u32) -> Result<()> {
    let stat = metadata(fd)?;
    ensure!(
        stat.st_mode & libc::S_IFMT == libc::S_IFDIR
            && (stat.st_uid == 0 || stat.st_uid == peer_uid)
            && stat.st_mode & 0o022 == 0,
        "Unix socket access denied"
    );
    Ok(())
}

pub(crate) fn pin(path: &Path, peer_uid: u32) -> Result<OwnedFd> {
    ensure_syntax(path)?;
    let mut parent = open(libc::AT_FDCWD, c"/", libc::O_PATH | libc::O_DIRECTORY)?;
    ensure_directory(&parent, peer_uid)?;
    let parts: Vec<_> = path
        .as_os_str()
        .as_bytes()
        .split(|b| *b == b'/')
        .skip(1)
        .collect();
    let (name, directories) = parts
        .split_last()
        .ok_or_else(|| anyhow::anyhow!("missing Unix socket name"))?;
    for part in directories {
        parent = open(
            parent.as_raw_fd(),
            &CString::new(*part)?,
            libc::O_PATH | libc::O_DIRECTORY,
        )?;
        ensure_directory(&parent, peer_uid)?;
    }
    let leaf = open(parent.as_raw_fd(), &CString::new(*name)?, libc::O_PATH)?;
    let stat = metadata(&leaf)?;
    ensure!(
        stat.st_mode & libc::S_IFMT == libc::S_IFSOCK && stat.st_uid == peer_uid,
        "Unix socket identity changed"
    );
    Ok(leaf)
}
