//! Thin libc helpers shared by the AF_PACKET and netlink sockets.
#![allow(unsafe_code)]
use std::{io, os::fd::RawFd, time::Duration};

pub(crate) fn set_recv_timeout(fd: RawFd, timeout: Duration) -> io::Result<()> {
    let tv = libc::timeval {
        tv_sec: timeout.as_secs() as libc::time_t,
        tv_usec: timeout.subsec_micros() as libc::suseconds_t,
    };
    setsockopt(fd, libc::SOL_SOCKET, libc::SO_RCVTIMEO, &tv)
}

pub(crate) fn set_recv_buffer(fd: RawFd, bytes: i32) -> io::Result<()> {
    setsockopt(fd, libc::SOL_SOCKET, libc::SO_RCVBUF, &bytes)
}

fn setsockopt<T>(fd: RawFd, level: i32, name: i32, value: &T) -> io::Result<()> {
    let rc = unsafe {
        libc::setsockopt(
            fd,
            level,
            name,
            value as *const T as *const libc::c_void,
            std::mem::size_of::<T>() as libc::socklen_t,
        )
    };
    if rc < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub(crate) fn recv(fd: RawFd, buf: &mut [u8], flags: i32) -> io::Result<usize> {
    let n = unsafe { libc::recv(fd, buf.as_mut_ptr() as *mut libc::c_void, buf.len(), flags) };
    if n < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(n as usize)
}

pub(crate) fn is_errno(err: &io::Error, codes: &[i32]) -> bool {
    err.raw_os_error().is_some_and(|code| codes.contains(&code))
}

/// Read timed out or was interrupted: retry.
pub(crate) fn is_timeout(err: &io::Error) -> bool {
    is_errno(err, &[libc::EAGAIN, libc::EWOULDBLOCK, libc::EINTR])
}

/// The interface behind the socket is gone.
pub(crate) fn is_interface_gone(err: &io::Error) -> bool {
    is_errno(err, &[libc::ENETDOWN, libc::ENXIO, libc::ENODEV])
}

/// The caller lacks the capability to open the socket; tests skip on this.
#[cfg(test)]
pub(crate) fn is_permission(err: &io::Error) -> bool {
    is_errno(err, &[libc::EPERM, libc::EACCES, libc::ENOENT])
}
