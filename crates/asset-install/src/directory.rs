#![allow(unsafe_code)]
use anyhow::{Context, ensure};
use std::{
    ffi::CString,
    fs::File,
    io,
    os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
    os::unix::ffi::OsStrExt,
    path::Path,
};

pub(crate) struct Directory(pub(crate) OwnedFd);

pub(crate) fn cstring(value: &[u8]) -> io::Result<CString> {
    CString::new(value).map_err(|_| io::Error::other("NUL in asset path"))
}

pub(crate) fn check(result: i32) -> io::Result<i32> {
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(result)
    }
}

impl Directory {
    pub(crate) fn open(path: &Path) -> anyhow::Result<Self> {
        ensure!(path.is_absolute(), "asset root must be absolute");
        let root = check(unsafe {
            libc::open(
                c"/".as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
            )
        })?;
        let mut directory = Self(unsafe { OwnedFd::from_raw_fd(root) });
        let mut names = Vec::new();
        for component in path.components() {
            match component {
                std::path::Component::RootDir => {}
                std::path::Component::Normal(name) => names.push(name.as_bytes()),
                _ => anyhow::bail!("invalid asset root"),
            }
        }
        for (index, name) in names.iter().enumerate() {
            // Ancestors need only search permission, as in path resolution; the root is read.
            let access = if index + 1 == names.len() {
                libc::O_RDONLY
            } else {
                libc::O_PATH
            };
            directory = Self(
                directory
                    .open_file(name, access | libc::O_DIRECTORY, false)?
                    .into(),
            );
        }
        Ok(directory)
    }

    pub(crate) fn child(&self, name: &[u8], no_mount: bool) -> io::Result<Self> {
        self.open_file(name, libc::O_RDONLY | libc::O_DIRECTORY, no_mount)
            .map(|file| Self(file.into()))
    }

    pub(crate) fn open_file(&self, name: &[u8], flags: i32, no_mount: bool) -> io::Result<File> {
        #[repr(C)]
        struct OpenHow {
            flags: u64,
            mode: u64,
            resolve: u64,
        }
        let name = cstring(name)?;
        // BENEATH, NO_MAGICLINKS and NO_SYMLINKS; tree mutations also forbid mount crossings.
        let how = OpenHow {
            flags: (flags
                | libc::O_NOFOLLOW
                | libc::O_CLOEXEC
                | if flags & libc::O_PATH == 0 {
                    libc::O_NONBLOCK
                } else {
                    0
                }) as u64,
            mode: 0,
            resolve: 0x0e | u64::from(no_mount),
        };
        let result = unsafe {
            libc::syscall(
                libc::SYS_openat2,
                self.fd(),
                name.as_ptr(),
                &how,
                std::mem::size_of::<OpenHow>(),
            )
        };
        if result < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(unsafe { File::from_raw_fd(result as i32) })
    }

    pub(crate) fn ensure_directory(
        &self,
        path: &[u8],
        mode: u32,
        no_mount: bool,
    ) -> anyhow::Result<Self> {
        let mut current = self.child(b".", false)?;
        for name in path.split(|byte| *byte == b'/') {
            let encoded = cstring(name)?;
            let result = unsafe { libc::mkdirat(current.fd(), encoded.as_ptr(), mode) };
            if result < 0 && io::Error::last_os_error().kind() != io::ErrorKind::AlreadyExists {
                return Err(io::Error::last_os_error().into());
            }
            if result == 0 {
                current.sync()?;
            }
            current = current
                .child(name, no_mount)
                .context("asset directory is a symlink or inaccessible")?;
        }
        Ok(current)
    }

    pub(crate) fn parent(
        &self,
        path: &[u8],
        create: bool,
        no_mount: bool,
    ) -> anyhow::Result<(Self, Vec<u8>)> {
        match path.iter().rposition(|byte| *byte == b'/') {
            Some(index) => {
                let parent = if create {
                    self.ensure_directory(&path[..index], 0o755, no_mount)?
                } else {
                    self.child(&path[..index], no_mount)?
                };
                Ok((parent, path[index + 1..].to_vec()))
            }
            None => Ok((self.child(b".", false)?, path.to_vec())),
        }
    }

    pub(crate) fn create_file(&self, name: &[u8]) -> io::Result<File> {
        let name = cstring(name)?;
        let raw = check(unsafe {
            libc::openat(
                self.fd(),
                name.as_ptr(),
                libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                0o600,
            )
        })?;
        Ok(unsafe { File::from_raw_fd(raw) })
    }

    pub(crate) fn stat(&self, name: &[u8]) -> io::Result<Option<libc::stat>> {
        let name = cstring(name)?;
        let mut stat = std::mem::MaybeUninit::uninit();
        let result = unsafe {
            libc::fstatat(
                self.fd(),
                name.as_ptr(),
                stat.as_mut_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            )
        };
        if result < 0 {
            let error = io::Error::last_os_error();
            return if error.kind() == io::ErrorKind::NotFound {
                Ok(None)
            } else {
                Err(error)
            };
        }
        Ok(Some(unsafe { stat.assume_init() }))
    }

    pub(crate) fn rename(
        &self,
        name: &[u8],
        destination: &Self,
        target: &[u8],
        exchange: bool,
    ) -> io::Result<()> {
        let name = cstring(name)?;
        let target = cstring(target)?;
        let flags = if exchange { libc::RENAME_EXCHANGE } else { 0 };
        // The raw syscall: static musl builds of the guest have no renameat2 wrapper.
        let result = unsafe {
            libc::syscall(
                libc::SYS_renameat2,
                self.fd(),
                name.as_ptr(),
                destination.fd(),
                target.as_ptr(),
                flags,
            )
        };
        if result < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub(crate) fn unlink(&self, name: &[u8], directory: bool) -> io::Result<()> {
        let name = cstring(name)?;
        check(unsafe {
            libc::unlinkat(
                self.fd(),
                name.as_ptr(),
                if directory { libc::AT_REMOVEDIR } else { 0 },
            )
        })?;
        Ok(())
    }

    pub(crate) fn sync(&self) -> io::Result<()> {
        check(unsafe { libc::fsync(self.fd()) }).map(|_| ())
    }
    pub(crate) fn fd(&self) -> RawFd {
        self.0.as_raw_fd()
    }
}

pub(crate) fn ownership(fd: RawFd, uid: u32, gid: u32, mode: u32) -> io::Result<()> {
    check(unsafe { libc::fchown(fd, uid, gid) })?;
    check(unsafe { libc::fchmod(fd, mode) })?;
    Ok(())
}

// Added execute/search bits stay within the access classes selected by the configured mode.
pub(crate) fn mode_with_execute(mode: u32, execute: u32) -> u32 {
    let allowed = ((mode & 0o444) >> 2) | ((mode & 0o222) >> 1);
    mode | (execute & allowed & 0o111)
}
