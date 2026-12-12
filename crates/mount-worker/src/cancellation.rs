#![allow(unsafe_code)]
use crate::WorkerHandle;
use std::{
    io,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    sync::Arc,
};

/// A pidfd keeps emergency cancellation independent of the worker command mutex.
#[derive(Clone)]
pub struct WorkerCancellation(Arc<OwnedFd>);

impl WorkerCancellation {
    /// A readable pidfd confirms process exit even before its owner reaps the child.
    pub fn is_exited(&self) -> io::Result<bool> {
        let mut descriptor = libc::pollfd {
            fd: self.0.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let result = unsafe { libc::poll(&mut descriptor, 1, 0) };
        if result < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(descriptor.revents & (libc::POLLIN | libc::POLLHUP) != 0)
    }

    pub fn terminate(&self) -> io::Result<()> {
        let result = unsafe {
            libc::syscall(
                libc::SYS_pidfd_send_signal,
                self.0.as_raw_fd(),
                libc::SIGKILL,
                std::ptr::null::<libc::siginfo_t>(),
                0,
            )
        };
        if result < 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(libc::ESRCH) {
                return Err(error);
            }
        }
        Ok(())
    }
}

impl WorkerCancellation {
    pub(crate) fn for_process(pid: u32) -> io::Result<Self> {
        let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) } as i32;
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let opened = unsafe { OwnedFd::from_raw_fd(fd) };
        let duplicate = unsafe { libc::fcntl(opened.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 10) };
        if duplicate < 0 {
            return Err(io::Error::last_os_error());
        }
        Self::from_pidfd(unsafe { OwnedFd::from_raw_fd(duplicate) })
    }
    pub(crate) fn from_pidfd(fd: OwnedFd) -> io::Result<Self> {
        let result = unsafe {
            libc::syscall(
                libc::SYS_pidfd_send_signal,
                fd.as_raw_fd(),
                0,
                std::ptr::null::<libc::siginfo_t>(),
                0,
            )
        };
        if result < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(Arc::new(fd)))
    }
    pub(crate) fn as_raw_fd(&self) -> i32 {
        self.0.as_raw_fd()
    }
}
impl WorkerHandle {
    pub fn cancellation(&self) -> io::Result<WorkerCancellation> {
        self.writer
            .clone()
            .ok_or_else(|| io::Error::other("mount worker identity is unavailable"))
    }
}
