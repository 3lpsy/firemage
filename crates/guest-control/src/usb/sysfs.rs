#![allow(unsafe_code)]
use std::{
    ffi::CString,
    fs::File,
    io::{self, Read},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::Path,
};

pub(super) struct Directory {
    file: File,
    owner: u32,
}

impl Directory {
    pub(super) fn open(path: &Path, owner: u32) -> io::Result<Self> {
        let file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(path)?;
        ensure_protected(&file, owner)?;
        Ok(Self { file, owner })
    }

    pub(super) fn child(&self, name: &str) -> io::Result<Self> {
        Ok(Self {
            file: self.open_at(name, libc::O_RDONLY | libc::O_DIRECTORY)?,
            owner: self.owner,
        })
    }

    pub(super) fn attribute(&self, name: &str, write: bool) -> io::Result<File> {
        let file = self.open_at(
            name,
            if write {
                libc::O_WRONLY
            } else {
                libc::O_RDONLY
            },
        )?;
        if !file.metadata()?.is_file() {
            return Err(io::Error::other(
                "USB/IP VHCI attribute is not a regular file",
            ));
        }
        Ok(file)
    }

    pub(super) fn read(&self, name: &str, limit: usize) -> io::Result<String> {
        let mut value = String::new();
        self.attribute(name, false)?
            .take(limit as u64 + 1)
            .read_to_string(&mut value)?;
        if value.len() > limit {
            return Err(io::Error::other("USB/IP VHCI attribute exceeds limit"));
        }
        Ok(value)
    }

    pub(super) fn names(&self) -> io::Result<Vec<std::ffi::OsString>> {
        let entries = std::fs::read_dir(format!("/proc/self/fd/{}", self.file.as_raw_fd()))?;
        let mut names = Vec::new();
        for entry in entries {
            if names.len() == 4096 {
                return Err(io::Error::other("USB/IP VHCI directory exceeds limit"));
            }
            names.push(entry?.file_name());
        }
        Ok(names)
    }

    // A dangling symlink or any other surviving node still blocks reuse; only ENOENT means absent.
    pub(super) fn is_absent(&self, name: &str) -> io::Result<bool> {
        let name = component(name)?;
        let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
        if unsafe {
            libc::fstatat(
                self.file.as_raw_fd(),
                name.as_ptr(),
                stat.as_mut_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            )
        } == 0
        {
            return Ok(false);
        }
        let error = io::Error::last_os_error();
        if error.kind() == io::ErrorKind::NotFound {
            Ok(true)
        } else {
            Err(error)
        }
    }

    fn open_at(&self, name: &str, flags: i32) -> io::Result<File> {
        let name = component(name)?;
        let fd = unsafe {
            libc::openat(
                self.file.as_raw_fd(),
                name.as_ptr(),
                flags | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK,
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let file = unsafe { File::from_raw_fd(fd) };
        ensure_protected(&file, self.owner)?;
        Ok(file)
    }
}

fn component(name: &str) -> io::Result<CString> {
    if name.is_empty() || name.contains('/') || matches!(name, "." | "..") {
        return Err(io::Error::other("invalid USB/IP VHCI path component"));
    }
    CString::new(name).map_err(io::Error::other)
}

fn ensure_protected(file: &File, owner: u32) -> io::Result<()> {
    let metadata = file.metadata()?;
    if metadata.uid() != owner || metadata.mode() & 0o022 != 0 {
        return Err(io::Error::other(
            "USB/IP VHCI paths must be owned and writable only by their trusted owner",
        ));
    }
    Ok(())
}
