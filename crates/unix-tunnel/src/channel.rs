#![allow(unsafe_code)]
use std::{
    io,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::net::UnixDatagram,
    },
};
pub(crate) const MAX: usize = 16384;

pub(crate) fn send(socket: &UnixDatagram, data: &[u8], fd: Option<RawFd>) -> io::Result<()> {
    if data.len() > MAX {
        return Err(io::Error::other("Unix connector message too large"));
    }
    let mut iov = libc::iovec {
        iov_base: data.as_ptr() as *mut _,
        iov_len: data.len(),
    };
    let mut control = [0usize; 8];
    let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    if let Some(fd) = fd {
        msg.msg_control = control.as_mut_ptr().cast();
        msg.msg_controllen = unsafe { libc::CMSG_SPACE(size_of::<RawFd>() as u32) } as usize;
        unsafe {
            let c = libc::CMSG_FIRSTHDR(&msg);
            (*c).cmsg_level = libc::SOL_SOCKET;
            (*c).cmsg_type = libc::SCM_RIGHTS;
            (*c).cmsg_len = libc::CMSG_LEN(size_of::<RawFd>() as u32) as usize;
            std::ptr::write(libc::CMSG_DATA(c).cast::<RawFd>(), fd);
        }
    }
    let n = unsafe { libc::sendmsg(socket.as_raw_fd(), &msg, libc::MSG_NOSIGNAL) };
    if n < 0 {
        Err(io::Error::last_os_error())
    } else if n as usize != data.len() {
        Err(io::Error::other("partial Unix connector message"))
    } else {
        Ok(())
    }
}

pub(crate) fn receive(socket: &UnixDatagram) -> io::Result<(Vec<u8>, Vec<OwnedFd>)> {
    let mut data = vec![0; MAX];
    let mut control = [0usize; 32];
    let mut iov = libc::iovec {
        iov_base: data.as_mut_ptr().cast(),
        iov_len: data.len(),
    };
    let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = control.as_mut_ptr().cast();
    msg.msg_controllen = size_of_val(&control);
    let n = unsafe { libc::recvmsg(socket.as_raw_fd(), &mut msg, libc::MSG_CMSG_CLOEXEC) };
    if n < 0 {
        return Err(io::Error::last_os_error());
    }
    let mut fds = Vec::new();
    let mut invalid = false;
    unsafe {
        let mut c = libc::CMSG_FIRSTHDR(&msg);
        while !c.is_null() {
            if (*c).cmsg_level != libc::SOL_SOCKET
                || (*c).cmsg_type != libc::SCM_RIGHTS
                || (*c).cmsg_len < libc::CMSG_LEN(0) as usize
            {
                invalid = true;
                c = libc::CMSG_NXTHDR(&msg, c);
                continue;
            }
            let bytes = (*c).cmsg_len - libc::CMSG_LEN(0) as usize;
            invalid |= !bytes.is_multiple_of(size_of::<RawFd>());
            for i in 0..bytes / size_of::<RawFd>() {
                fds.push(OwnedFd::from_raw_fd(std::ptr::read(
                    libc::CMSG_DATA(c).cast::<RawFd>().add(i),
                )));
            }
            c = libc::CMSG_NXTHDR(&msg, c);
        }
    }
    if invalid || msg.msg_flags & (libc::MSG_TRUNC | libc::MSG_CTRUNC) != 0 || fds.len() > 1 {
        return Err(io::Error::other("invalid Unix connector message"));
    }
    data.truncate(n as usize);
    Ok((data, fds))
}
