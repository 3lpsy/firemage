#![allow(unsafe_code)]
use std::ffi::{CStr, CString};
use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};

pub(crate) fn cstring(bytes: &[u8]) -> io::Result<CString> {
    CString::new(bytes).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "NUL in path"))
}

pub(crate) fn cvt(ret: libc::c_int) -> io::Result<libc::c_int> {
    if ret < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(ret)
    }
}

// The raw syscall: static musl builds of the guest have no renameat2 wrapper.
pub(crate) fn rename_at(
    from_directory: RawFd,
    from: &CStr,
    to_directory: RawFd,
    to: &CStr,
    flags: u32,
) -> io::Result<()> {
    let result = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            from_directory,
            from.as_ptr(),
            to_directory,
            to.as_ptr(),
            flags,
        )
    };
    if result < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub(crate) fn open_beneath(root: RawFd, path: &[u8], flags: i32) -> io::Result<OwnedFd> {
    #[repr(C)]
    struct OpenHow {
        flags: u64,
        mode: u64,
        resolve: u64,
    }
    let path = cstring(path)?;
    // BENEATH | NO_SYMLINKS | NO_MAGICLINKS | NO_XDEV, with no fallback.
    let how = OpenHow {
        flags: (flags | libc::O_CLOEXEC | libc::O_NOFOLLOW) as u64,
        mode: 0,
        resolve: 0x0f,
    };
    let fd = unsafe {
        libc::syscall(
            libc::SYS_openat2,
            root,
            path.as_ptr(),
            &how,
            std::mem::size_of::<OpenHow>(),
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { OwnedFd::from_raw_fd(fd as i32) })
}

pub(crate) fn stat(fd: RawFd) -> io::Result<libc::stat> {
    let mut value = std::mem::MaybeUninit::uninit();
    cvt(unsafe { libc::fstat(fd, value.as_mut_ptr()) })?;
    Ok(unsafe { value.assume_init() })
}

pub(crate) fn stat_at(fd: RawFd, name: &[u8]) -> io::Result<libc::stat> {
    let name = cstring(name)?;
    stat_at_cstr(fd, &name)
}

pub(crate) fn stat_at_cstr(fd: RawFd, name: &CStr) -> io::Result<libc::stat> {
    let mut value = std::mem::MaybeUninit::uninit();
    cvt(unsafe {
        libc::fstatat(
            fd,
            name.as_ptr(),
            value.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    })?;
    Ok(unsafe { value.assume_init() })
}

pub(crate) fn list_bounded(
    fd: RawFd,
    limit: usize,
    checkpoint: &mut dyn FnMut() -> io::Result<()>,
) -> io::Result<Vec<Vec<u8>>> {
    let duplicate = cvt(unsafe {
        libc::openat(
            fd,
            c".".as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
        )
    })?;
    let dir = unsafe { libc::fdopendir(duplicate) };
    if dir.is_null() {
        unsafe { libc::close(duplicate) };
        return Err(io::Error::last_os_error());
    }
    let mut names = Vec::new();
    let result = loop {
        if names.len().is_multiple_of(256)
            && let Err(error) = checkpoint()
        {
            break Err(error);
        }
        unsafe { *libc::__errno_location() = 0 };
        let entry = unsafe { libc::readdir(dir) };
        if entry.is_null() {
            let code = unsafe { *libc::__errno_location() };
            break if code == 0 {
                Ok(())
            } else {
                Err(io::Error::from_raw_os_error(code))
            };
        }
        let name = unsafe { std::ffi::CStr::from_ptr((*entry).d_name.as_ptr()) }.to_bytes();
        if name != b"." && name != b".." {
            names.push(name.to_vec());
        }
        if names.len() > limit {
            break Err(io::Error::other("directory exceeds entry limit"));
        }
    };
    unsafe { libc::closedir(dir) };
    result?;
    names.sort();
    Ok(names)
}

pub(crate) fn is_same(a: &libc::stat, b: &libc::stat) -> bool {
    a.st_dev == b.st_dev
        && a.st_ino == b.st_ino
        && a.st_size == b.st_size
        && a.st_mode == b.st_mode
        && a.st_nlink == b.st_nlink
        && a.st_mtime == b.st_mtime
        && a.st_mtime_nsec == b.st_mtime_nsec
        && a.st_ctime == b.st_ctime
        && a.st_ctime_nsec == b.st_ctime_nsec
}

pub(crate) fn sync(fd: RawFd) -> io::Result<()> {
    cvt(unsafe { libc::fsync(fd) }).map(|_| ())
}

pub(crate) fn file(fd: OwnedFd) -> File {
    File::from(fd)
}

pub(crate) fn duplicate(fd: RawFd) -> io::Result<OwnedFd> {
    let copy = cvt(unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 3) })?;
    Ok(unsafe { OwnedFd::from_raw_fd(copy) })
}

pub(crate) fn read_link(fd: RawFd, name: &[u8]) -> io::Result<Vec<u8>> {
    let name = cstring(name)?;
    let mut bytes = vec![0u8; 4097];
    let len =
        unsafe { libc::readlinkat(fd, name.as_ptr(), bytes.as_mut_ptr().cast(), bytes.len()) };
    if len < 0 {
        return Err(io::Error::last_os_error());
    }
    if len > 4096 {
        return Err(io::Error::other("symlink target too long"));
    }
    bytes.truncate(len as usize);
    Ok(bytes)
}

pub(crate) fn parent(root: &OwnedFd, path: &[u8]) -> io::Result<(OwnedFd, Vec<u8>)> {
    match path.iter().rposition(|b| *b == b'/') {
        Some(index) => Ok((
            open_beneath(
                root.as_raw_fd(),
                &path[..index],
                libc::O_RDONLY | libc::O_DIRECTORY,
            )?,
            path[index + 1..].to_vec(),
        )),
        None => Ok((duplicate(root.as_raw_fd())?, path.to_vec())),
    }
}
