#![allow(unsafe_code)]
use anyhow::Context;
use firemage_wire::{ensure_guest_path, ensure_name};
use std::{
    ffi::CString,
    fs::File,
    io,
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::fs::{DirBuilderExt, OpenOptionsExt},
    },
    path::Path,
};

pub(super) struct OutputDirectory(File);

impl OutputDirectory {
    /// The operator chooses the base; every descendant is opened without following links.
    pub(super) fn open(base: &Path, vm: &str, run: Option<u32>) -> anyhow::Result<Self> {
        ensure_name(vm)?;
        create_private(base)?;
        let base = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_CLOEXEC)
            .open(base)?;
        let directory = Self(base).child(vm)?;
        match run {
            Some(run) => directory.child(&run.to_string()),
            None => Ok(directory),
        }
    }

    fn child(&self, name: &str) -> anyhow::Result<Self> {
        let name = CString::new(name)?;
        let result = unsafe { libc::mkdirat(self.0.as_raw_fd(), name.as_ptr(), 0o700) };
        if result < 0 && io::Error::last_os_error().kind() != io::ErrorKind::AlreadyExists {
            return Err(io::Error::last_os_error().into());
        }
        let fd = unsafe {
            libc::openat(
                self.0.as_raw_fd(),
                name.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error())
                .context("output directory is a symlink or inaccessible");
        }
        Ok(Self(unsafe { File::from_raw_fd(fd) }))
    }

    pub(super) fn write(&self, guest_path: &str, bytes: &[u8]) -> anyhow::Result<()> {
        ensure_guest_path(guest_path)?;
        let mut directory = Self(self.0.try_clone()?);
        let mut components = guest_path.split('/').peekable();
        while let Some(component) = components.next() {
            if components.peek().is_some() {
                directory = directory.child(component)?;
            } else {
                // Keep the parent pinned through temporary creation and atomic replacement.
                let parent = format!("/proc/self/fd/{}", directory.0.as_raw_fd());
                return firemage_config::write_private(&Path::new(&parent).join(component), bytes);
            }
        }
        unreachable!("validated guest path has a filename")
    }
}

/// Creates the chosen base with private new directories; existing modes stay unchanged.
fn create_private(path: &Path) -> io::Result<()> {
    let mut missing = Vec::new();
    let mut current = path;
    while !current.exists() {
        missing.push(current);
        current = match current.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent,
            _ => break,
        };
    }
    for dir in missing.into_iter().rev() {
        std::fs::DirBuilder::new().mode(0o700).create(dir)?;
    }
    Ok(())
}
