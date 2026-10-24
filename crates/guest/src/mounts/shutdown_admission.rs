use std::{
    fs::File,
    io,
    io::Write,
    os::fd::{AsRawFd, FromRawFd},
};

const MARKER: &std::ffi::CStr = c"shutdown";

pub(crate) struct Admission {
    directory: File,
    boot: [u8; 36],
}

impl Admission {
    pub(crate) fn is_shutdown() -> bool {
        match std::fs::symlink_metadata(super::control::STATE) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return false,
            Err(_) => return true,
            Ok(_) => {}
        }
        Self::open()
            .and_then(|admission| admission.ensure_running())
            .is_err()
    }

    pub(crate) fn open() -> io::Result<Self> {
        let directory = crate::control::directory(super::control::STATE, true)?;
        let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id")?;
        let boot: [u8; 36] = boot
            .trim()
            .as_bytes()
            .try_into()
            .map_err(|_| io::Error::other("invalid guest boot identity"))?;
        Ok(Self { directory, boot })
    }

    // Also called after fork: fixed storage and async-signal-safe syscalls only.
    pub(crate) fn ensure_running(&self) -> io::Result<()> {
        self.ensure_running_as(0)
    }

    fn ensure_running_as(&self, owner: libc::uid_t) -> io::Result<()> {
        let fd = unsafe {
            libc::openat(
                self.directory.as_raw_fd(),
                MARKER.as_ptr(),
                libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK,
            )
        };
        if fd < 0 {
            let error = io::Error::last_os_error();
            return if error.raw_os_error() == Some(libc::ENOENT) {
                Ok(())
            } else {
                Err(error)
            };
        }
        let mut stat: libc::stat = unsafe { std::mem::zeroed() };
        let mut bytes = [0u8; 37];
        let valid = unsafe { libc::fstat(fd, &mut stat) } == 0
            && stat.st_mode & libc::S_IFMT == libc::S_IFREG
            && stat.st_uid == owner
            && stat.st_mode & 0o022 == 0;
        let count = if valid {
            unsafe { libc::read(fd, bytes.as_mut_ptr().cast(), bytes.len()) }
        } else {
            -1
        };
        unsafe { libc::close(fd) };
        if count != 36 || bytes[..36] == self.boot {
            return Err(io::Error::from_raw_os_error(libc::ESHUTDOWN));
        }
        Ok(())
    }

    pub(super) fn publish(&self) -> io::Result<()> {
        let name = std::ffi::CString::new(format!(".shutdown-{}", uuid::Uuid::new_v4())).unwrap();
        let fd = unsafe {
            libc::openat(
                self.directory.as_raw_fd(),
                name.as_ptr(),
                libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                0o600,
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let mut file = unsafe { File::from_raw_fd(fd) };
        let result = (|| {
            file.write_all(&self.boot)?;
            if unsafe {
                libc::renameat(
                    self.directory.as_raw_fd(),
                    name.as_ptr(),
                    self.directory.as_raw_fd(),
                    MARKER.as_ptr(),
                )
            } != 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        })();
        if result.is_err() {
            unsafe { libc::unlinkat(self.directory.as_raw_fd(), name.as_ptr(), 0) };
        }
        result
    }
}

#[cfg(test)]
#[path = "tests/shutdown_admission_tests.rs"]
mod tests;
