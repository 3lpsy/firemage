#![allow(unsafe_code)]
use firemage_mount_types::Permissions;
use std::{fs::File, io, os::fd::AsRawFd, os::unix::fs::MetadataExt};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Metadata {
    pub(super) uid: u32,
    pub(super) gid: u32,
    pub(super) mode: u32,
}

impl Metadata {
    pub(super) fn read(directory: &File) -> io::Result<Self> {
        let metadata = directory.metadata()?;
        Ok(Self {
            uid: metadata.uid(),
            gid: metadata.gid(),
            mode: metadata.mode() & 0o7777,
        })
    }
}

pub(crate) trait Operations {
    fn apply(&mut self, directory: &File, permissions: &Permissions) -> io::Result<()>;
    fn restore(&mut self, directory: &File, metadata: Metadata) -> io::Result<()>;
}

pub(crate) struct System;
impl Operations for System {
    fn apply(&mut self, directory: &File, permissions: &Permissions) -> io::Result<()> {
        permissions.ensure_valid().map_err(io::Error::other)?;
        let original = Metadata::read(directory)?;
        let uid = permissions.uid.unwrap_or(original.uid);
        let gid = permissions.gid.unwrap_or(original.gid);
        if uid != original.uid || gid != original.gid {
            chown(
                directory,
                permissions.uid.unwrap_or(u32::MAX),
                permissions.gid.unwrap_or(u32::MAX),
            )?;
        }
        chmod(directory, permissions.directory_mode)
    }

    fn restore(&mut self, directory: &File, metadata: Metadata) -> io::Result<()> {
        let current = Metadata::read(directory)?;
        if current.uid != metadata.uid || current.gid != metadata.gid {
            chown(directory, metadata.uid, metadata.gid)?;
        }
        // Chown can clear special mode bits; restore the complete original mode afterwards.
        chmod(directory, metadata.mode)
    }
}

fn chown(directory: &File, uid: u32, gid: u32) -> io::Result<()> {
    if unsafe { libc::fchown(directory.as_raw_fd(), uid, gid) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn chmod(directory: &File, mode: u32) -> io::Result<()> {
    if unsafe { libc::fchmod(directory.as_raw_fd(), mode) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}
