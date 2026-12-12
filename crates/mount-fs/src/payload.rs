#![allow(unsafe_code)]
use crate::{FilesystemEndpoint, sys};
use firemage_mount_types::{Entry, EntryKind};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{self, Read, Write},
    os::fd::AsRawFd,
};

impl FilesystemEndpoint {
    pub(crate) fn prepare_payload(
        &self,
        file: &mut File,
        desired: &Entry,
        input: &mut dyn Read,
    ) -> io::Result<()> {
        let EntryKind::File { size, digest } = &desired.kind else {
            return Err(io::Error::other("mount payload is not an ordinary file"));
        };
        let mut sparse = firemage_mount_sync::SparseWriter::new(&mut *file, *size);
        let mut hasher = Sha256::new();
        let mut total = 0u64;
        let mut buffer = [0; 65536];
        loop {
            if let Some(operation) = &self.operation {
                operation.checkpoint()?;
            }
            let count = input.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            total = total
                .checked_add(count as u64)
                .ok_or_else(|| io::Error::other("file size overflow"))?;
            if total > *size {
                return Err(io::Error::other("mount transfer exceeds declared size"));
            }
            hasher.update(&buffer[..count]);
            sparse.write_all(&buffer[..count])?;
        }
        let actual: [u8; 32] = hasher.finalize().into();
        if total != *size || actual != *digest {
            return Err(io::Error::other("mount content digest mismatch"));
        }
        sparse.finish()?;
        self.metadata(file.as_raw_fd(), desired, false)?;
        Ok(())
    }

    pub(crate) fn metadata(&self, fd: i32, entry: &Entry, directory: bool) -> io::Result<()> {
        if self.permissions.uid.is_some() || self.permissions.gid.is_some() {
            sys::cvt(unsafe {
                libc::fchown(
                    fd,
                    self.permissions.uid.unwrap_or(u32::MAX),
                    self.permissions.gid.unwrap_or(u32::MAX),
                )
            })?;
        }
        self.apply_xattrs(fd, &entry.xattrs)?;
        let mode = if directory {
            self.permissions.directory_mode
        } else {
            self.permissions.file_mode | (entry.mode & 0o111)
        };
        sys::cvt(unsafe { libc::fchmod(fd, mode) })?;
        if let Some(ns) = entry.modified_ns {
            let times = [
                libc::timespec {
                    tv_sec: 0,
                    tv_nsec: libc::UTIME_OMIT,
                },
                libc::timespec {
                    tv_sec: ns.div_euclid(1_000_000_000),
                    tv_nsec: ns.rem_euclid(1_000_000_000),
                },
            ];
            sys::cvt(unsafe { libc::futimens(fd, times.as_ptr()) })?;
        }
        Ok(())
    }
}
