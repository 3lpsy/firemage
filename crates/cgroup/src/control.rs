#![allow(unsafe_code)]
use anyhow::{Context, Result, ensure};
use std::{
    ffi::{CStr, CString},
    fs::{File, OpenOptions},
    io::{Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Component, Path},
};

pub const ROOT: &str = "/sys/fs/cgroup";

/// Opens `name` below `parent` without following links and requires a trusted cgroup entry.
pub fn open(parent: &File, name: &CStr, flags: i32) -> Result<File> {
    let fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            name.as_ptr(),
            flags | libc::O_CLOEXEC | libc::O_NOFOLLOW,
        )
    };
    if fd < 0 {
        return Err(std::io::Error::last_os_error()).context("open cgroup control");
    }
    let file = unsafe { File::from_raw_fd(fd) };
    ensure_trusted(&file)?;
    let metadata = file.metadata()?;
    ensure!(
        if flags & libc::O_DIRECTORY != 0 {
            metadata.is_dir()
        } else {
            metadata.is_file()
        },
        "unexpected cgroup entry type"
    );
    Ok(file)
}

/// Requires cgroup v2, root ownership and no group or other write access.
pub fn ensure_trusted(file: &File) -> Result<()> {
    let metadata = file.metadata()?;
    let mut filesystem = std::mem::MaybeUninit::<libc::statfs>::uninit();
    ensure!(
        unsafe { libc::fstatfs(file.as_raw_fd(), filesystem.as_mut_ptr()) } == 0,
        "inspect cgroup filesystem"
    );
    ensure!(
        unsafe { filesystem.assume_init() }.f_type == 0x63677270
            && metadata.uid() == 0
            && metadata.mode() & 0o022 == 0,
        "Firemage requires a root-controlled cgroup v2 hierarchy"
    );
    Ok(())
}

/// Opens a child cgroup directory, first creating it when `create` is set.
pub fn child(parent: &File, name: &str, create: bool) -> Result<File> {
    let name = CString::new(name)?;
    if create && unsafe { libc::mkdirat(parent.as_raw_fd(), name.as_ptr(), 0o755) } != 0 {
        let error = std::io::Error::last_os_error();
        if error.kind() != std::io::ErrorKind::AlreadyExists {
            return Err(error.into());
        }
    }
    open(parent, &name, libc::O_RDONLY | libc::O_DIRECTORY)
}

/// Reads a bounded control file.
pub fn text(parent: &File, name: &CStr) -> Result<String> {
    let mut value = String::new();
    open(parent, name, libc::O_RDONLY)?
        .take(4097)
        .read_to_string(&mut value)?;
    ensure!(value.len() <= 4096, "cgroup control exceeds bound");
    Ok(value)
}

pub fn write(parent: &File, name: &CStr, value: &[u8]) -> Result<()> {
    open(parent, name, libc::O_WRONLY)?
        .write_all(value)
        .context("update cgroup control")
}

/// A relative cgroup path of 1-8 plain components below the root.
pub fn ensure_relative(path: &str) -> Result<()> {
    ensure!(
        !path.is_empty()
            && path.len() <= 255
            && !path.starts_with('/')
            && !path.ends_with('/')
            && !path.contains("//")
            && !path.chars().any(char::is_control)
            && path.split('/').all(|part| part != "." && part != ".."),
        "invalid relative cgroup path"
    );
    let components: Vec<_> = Path::new(path).components().collect();
    ensure!(
        components.len() <= 8
            && components
                .iter()
                .all(|value| matches!(value, Component::Normal(_))),
        "invalid cgroup path components"
    );
    Ok(())
}

/// The trusted hierarchy root, opened without following links.
pub fn open_root() -> Result<File> {
    let root = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NOFOLLOW)
        .open(ROOT)?;
    ensure_trusted(&root)?;
    Ok(root)
}

/// Opens `relative` below the root through trusted components, creating missing ones on request.
pub fn open_path(relative: &str, create: bool) -> Result<File> {
    ensure_relative(relative)?;
    let mut directory = open_root()?;
    for name in relative.split('/') {
        directory = child(&directory, name, create)?;
    }
    Ok(directory)
}
