#![allow(unsafe_code)]
use super::record::Record;
use std::{
    fs::File,
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::fs::MetadataExt,
    },
};

const MAX_BYTES: usize = firemage_guest_control_protocol::MAX_FRAME_BYTES;
const RECORD: &std::ffi::CStr = c"run.json";

pub(super) struct Storage {
    directory: File,
    owner: u32,
}

impl Storage {
    // A separate description serializes final-flush writers across helper processes.
    pub(super) fn flush_lock(&self) -> io::Result<File> {
        let fd = unsafe {
            libc::openat(
                self.directory.as_raw_fd(),
                c".".as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let lock = unsafe { File::from_raw_fd(fd) };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
                return Ok(lock);
            }
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::WouldBlock {
                return Err(error);
            }
            if std::time::Instant::now() >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "final synchronization request is busy",
                ));
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
    pub(super) fn new(directory: File) -> Self {
        Self {
            directory,
            owner: 0,
        }
    }
    #[cfg(test)]
    pub(super) fn for_test(directory: File) -> Self {
        Self {
            directory,
            owner: unsafe { libc::geteuid() },
        }
    }
    pub(super) fn load(&self) -> io::Result<Option<Record>> {
        let Some(bytes) = self.read(RECORD)? else {
            return Ok(None);
        };
        let record: Record = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
        record.ensure_valid()?;
        Ok(Some(record))
    }

    pub(super) fn read(&self, name: &std::ffi::CStr) -> io::Result<Option<Vec<u8>>> {
        let fd = unsafe {
            libc::openat(
                self.directory.as_raw_fd(),
                name.as_ptr(),
                libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            let error = io::Error::last_os_error();
            return if error.kind() == io::ErrorKind::NotFound {
                Ok(None)
            } else {
                Err(error)
            };
        }
        let file = unsafe { File::from_raw_fd(fd) };
        let metadata = file.metadata()?;
        if !metadata.is_file()
            || metadata.uid() != self.owner
            || metadata.mode() & 0o077 != 0
            || metadata.nlink() != 1
        {
            return Err(io::Error::other("guest run record has unsafe identity"));
        }
        let mut bytes = vec![];
        file.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes)?;
        if bytes.len() > MAX_BYTES {
            return Err(io::Error::other("guest run record exceeds limit"));
        }
        Ok(Some(bytes))
    }

    pub(super) fn remove(&self, name: &std::ffi::CStr) -> io::Result<()> {
        if unsafe { libc::unlinkat(self.directory.as_raw_fd(), name.as_ptr(), 0) } < 0 {
            let error = io::Error::last_os_error();
            return if error.kind() == io::ErrorKind::NotFound {
                Ok(())
            } else {
                Err(error)
            };
        }
        self.directory.sync_all()
    }

    pub(super) fn save(&self, record: &Record) -> io::Result<()> {
        record.ensure_valid()?;
        self.replace(
            RECORD,
            &serde_json::to_vec(record).map_err(io::Error::other)?,
        )
    }

    pub(super) fn ready(&self, record: &Record) -> io::Result<()> {
        self.replace(c"ready", &serde_json::to_vec(&serde_json::json!({
            "version": 2, "run_token": record.progress.run_token, "bindings": record.boot_bindings,
        })).map_err(io::Error::other)?)
    }

    pub(super) fn replace(&self, name: &std::ffi::CStr, bytes: &[u8]) -> io::Result<()> {
        if bytes.len() > MAX_BYTES {
            return Err(io::Error::other("guest run record exceeds limit"));
        }
        let temporary = std::ffi::CString::new(format!(".run-{}", uuid::Uuid::new_v4()))
            .map_err(io::Error::other)?;
        let fd = unsafe {
            libc::openat(
                self.directory.as_raw_fd(),
                temporary.as_ptr(),
                libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                0o600,
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let mut file = unsafe { File::from_raw_fd(fd) };
        let result = (|| {
            file.write_all(bytes)?;
            file.sync_all()?;
            if unsafe {
                libc::renameat(
                    self.directory.as_raw_fd(),
                    temporary.as_ptr(),
                    self.directory.as_raw_fd(),
                    name.as_ptr(),
                )
            } < 0
            {
                return Err(io::Error::last_os_error());
            }
            self.directory.sync_all()
        })();
        if result.is_err() {
            unsafe {
                libc::unlinkat(self.directory.as_raw_fd(), temporary.as_ptr(), 0);
            }
        }
        result
    }
}
