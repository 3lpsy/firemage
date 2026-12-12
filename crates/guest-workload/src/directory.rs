#![allow(unsafe_code)]
use std::{
    ffi::CString,
    fs::File,
    io,
    os::fd::{AsRawFd, FromRawFd},
    os::unix::fs::MetadataExt,
};

/// Opens each component from a pinned directory; no pathname is reopened after validation.
pub fn directory(path: &str, private: bool) -> io::Result<File> {
    directory_checked(path, private, |_| Ok(()))
}

pub fn directory_checked(
    path: &str,
    private: bool,
    check: impl FnMut(&File) -> io::Result<()>,
) -> io::Result<File> {
    if !path.starts_with('/') || path == "/" {
        return Err(io::Error::other("expected an absolute directory path"));
    }
    directory_at_checked(File::open("/")?, &path[1..], private, check)
}

#[cfg(test)]
pub(super) fn directory_at(current: File, path: &str, private: bool) -> io::Result<File> {
    directory_at_checked(current, path, private, |_| Ok(()))
}

fn directory_at_checked(
    mut current: File,
    path: &str,
    private: bool,
    mut check: impl FnMut(&File) -> io::Result<()>,
) -> io::Result<File> {
    check(&current)?;
    let mut components = path.split('/').peekable();
    while let Some(component) = components.next() {
        if component.is_empty() || component == "." || component == ".." {
            return Err(io::Error::other("invalid directory component"));
        }
        let name = CString::new(component)?;
        let mode = if private { 0o700 } else { 0o755 };
        if unsafe { libc::mkdirat(current.as_raw_fd(), name.as_ptr(), mode) } < 0
            && io::Error::last_os_error().raw_os_error() != Some(libc::EEXIST)
        {
            return Err(io::Error::last_os_error());
        }
        // Ancestors need only search permission, as in path resolution; the target is read.
        let access = if components.peek().is_none() {
            libc::O_RDONLY
        } else {
            libc::O_PATH
        };
        let fd = unsafe {
            libc::openat(
                current.as_raw_fd(),
                name.as_ptr(),
                access | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        current = unsafe { File::from_raw_fd(fd) };
        check(&current)?;
        if private {
            let metadata = current.metadata()?;
            if metadata.uid() != 0 || metadata.mode() & 0o022 != 0 {
                return Err(io::Error::other(
                    "guest control state has unsafe ownership or permissions",
                ));
            }
        }
    }
    if private && current.metadata()?.mode() & 0o077 != 0 {
        return Err(io::Error::other(
            "guest control state directory must be private",
        ));
    }
    Ok(current)
}

pub fn ensure_root() -> io::Result<()> {
    if unsafe { libc::geteuid() } != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "managed guest services require root",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
