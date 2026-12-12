#![allow(unsafe_code)]
use std::{
    io,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::net::UnixStream,
    },
};

/// Room for two descriptors, so a sender that attaches more is detected instead of truncated.
const CONTROL: usize = 64;

/// Sends `data` with `fds` attached to its first byte.
pub fn send_with_fds(stream: &UnixStream, data: &[u8], fds: &[RawFd]) -> io::Result<()> {
    let bytes = size_of_val(fds) as u32;
    let mut control = [0u64; CONTROL / 8];
    let mut iov = libc::iovec {
        iov_base: data.as_ptr() as *mut _,
        iov_len: data.len(),
    };
    let mut message: libc::msghdr = unsafe { std::mem::zeroed() };
    message.msg_iov = &mut iov;
    message.msg_iovlen = 1;
    message.msg_control = control.as_mut_ptr().cast();
    message.msg_controllen = unsafe { libc::CMSG_SPACE(bytes) } as _;
    if message.msg_controllen > CONTROL as _ {
        return Err(io::Error::other("too many descriptors"));
    }
    unsafe {
        let header = libc::CMSG_FIRSTHDR(&message);
        (*header).cmsg_level = libc::SOL_SOCKET;
        (*header).cmsg_type = libc::SCM_RIGHTS;
        (*header).cmsg_len = libc::CMSG_LEN(bytes) as _;
        let data = libc::CMSG_DATA(header).cast::<RawFd>();
        for (index, fd) in fds.iter().enumerate() {
            std::ptr::write_unaligned(data.add(index), *fd);
        }
    }
    let sent = unsafe { libc::sendmsg(stream.as_raw_fd(), &message, libc::MSG_NOSIGNAL) };
    if sent < 0 {
        return Err(io::Error::last_os_error());
    }
    use std::io::Write;
    (&*stream).write_all(&data[sent as usize..])
}

/// Receives bytes and exactly one descriptor, close-on-exec. Truncated control data or any
/// other descriptor count is refused, and every received descriptor is closed then.
pub fn recv_with_fd(stream: &UnixStream, buffer: &mut [u8]) -> io::Result<(usize, OwnedFd)> {
    let mut control = [0u64; CONTROL / 8];
    let mut iov = libc::iovec {
        iov_base: buffer.as_mut_ptr().cast(),
        iov_len: buffer.len(),
    };
    let mut message: libc::msghdr = unsafe { std::mem::zeroed() };
    message.msg_iov = &mut iov;
    message.msg_iovlen = 1;
    message.msg_control = control.as_mut_ptr().cast();
    message.msg_controllen = CONTROL as _;
    let received =
        unsafe { libc::recvmsg(stream.as_raw_fd(), &mut message, libc::MSG_CMSG_CLOEXEC) };
    if received < 0 {
        return Err(io::Error::last_os_error());
    }
    let mut fds = Vec::new();
    unsafe {
        let mut header = libc::CMSG_FIRSTHDR(&message);
        while !header.is_null() {
            if (*header).cmsg_level == libc::SOL_SOCKET && (*header).cmsg_type == libc::SCM_RIGHTS {
                let bytes = (*header).cmsg_len as usize - libc::CMSG_LEN(0) as usize;
                let data = libc::CMSG_DATA(header).cast::<RawFd>();
                for index in 0..bytes / size_of::<RawFd>() {
                    let fd = std::ptr::read_unaligned(data.add(index));
                    fds.push(OwnedFd::from_raw_fd(fd));
                }
            }
            header = libc::CMSG_NXTHDR(&message, header);
        }
    }
    match (
        message.msg_flags & libc::MSG_CTRUNC,
        <[OwnedFd; 1]>::try_from(fds),
    ) {
        (0, Ok([descriptor])) => Ok((received as usize, descriptor)),
        _ => Err(io::Error::other("expected exactly one terminal descriptor")),
    }
}

/// Whether `fd` is a PTY master (`TIOCGPTN` succeeds only there).
pub fn is_pty_master(fd: RawFd) -> bool {
    let mut number: libc::c_uint = 0;
    unsafe { libc::ioctl(fd, libc::TIOCGPTN as _, &mut number) >= 0 }
}

/// The connected peer's uid.
pub fn peer_uid(stream: &UnixStream) -> io::Result<libc::uid_t> {
    let mut credentials: libc::ucred = unsafe { std::mem::zeroed() };
    let mut length = size_of::<libc::ucred>() as libc::socklen_t;
    if unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut credentials as *mut libc::ucred).cast(),
            &mut length,
        )
    } < 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(credentials.uid)
}
