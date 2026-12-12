use crate::{
    decide::{DirectoryFacts, SocketFacts},
    path::{metadata, open},
};
use anyhow::{Result, ensure};
use std::{
    ffi::CString,
    os::{
        fd::{AsRawFd, OwnedFd},
        unix::ffi::OsStrExt,
    },
    path::{Path, PathBuf},
};

/// Facts about a socket path plus an `O_PATH` handle that keeps its inode from being reused.
pub struct Inspection {
    pub facts: SocketFacts,
    pub(crate) leaf: OwnedFd,
}

/// Stats every component without following links, connecting or reading data.
/// A missing component is a `NotFound` I/O error; a non-socket leaf is refused.
pub fn inspect(path: &Path) -> Result<Inspection> {
    crate::path::ensure_syntax(path)?;
    let mut current = PathBuf::from("/");
    let mut parent = open(libc::AT_FDCWD, c"/", libc::O_PATH | libc::O_DIRECTORY)?;
    let mut ancestors = vec![directory(&parent, &current)?];
    let parts: Vec<_> = path
        .as_os_str()
        .as_bytes()
        .split(|b| *b == b'/')
        .skip(1)
        .collect();
    let (leaf, directories) = parts
        .split_last()
        .ok_or_else(|| anyhow::anyhow!("missing Unix socket name"))?;
    for part in directories {
        current.push(std::ffi::OsStr::from_bytes(part));
        parent = open(
            parent.as_raw_fd(),
            &CString::new(*part)?,
            libc::O_PATH | libc::O_DIRECTORY,
        )?;
        ancestors.push(directory(&parent, &current)?);
    }
    let leaf = open(parent.as_raw_fd(), &CString::new(*leaf)?, libc::O_PATH)?;
    let stat = metadata(&leaf)?;
    ensure!(
        stat.st_mode & libc::S_IFMT == libc::S_IFSOCK,
        "socket {}: not a Unix socket",
        path.display()
    );
    Ok(Inspection {
        facts: SocketFacts {
            path: path.into(),
            ancestors,
            owner: stat.st_uid,
            device: stat.st_dev,
            inode: stat.st_ino,
        },
        leaf,
    })
}

fn directory(fd: &OwnedFd, path: &Path) -> Result<DirectoryFacts> {
    let stat = metadata(fd)?;
    Ok(DirectoryFacts {
        path: path.into(),
        uid: stat.st_uid,
        mode: stat.st_mode,
    })
}
