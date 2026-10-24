use std::{
    io,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::net::UnixDatagram,
    },
};
pub fn send(socket: &UnixDatagram, data: &[u8], fd: Option<RawFd>) -> io::Result<()> {
    send_fds(socket, data, &fd.into_iter().collect::<Vec<_>>())
}
pub fn send_fds(socket: &UnixDatagram, data: &[u8], fds: &[RawFd]) -> io::Result<()> {
    if fds.len() > 4 {
        return Err(io::Error::other("too many protocol descriptors"));
    }
    let mut iov = libc::iovec {
        iov_base: data.as_ptr() as *mut _,
        iov_len: data.len(),
    };
    let mut control = [0usize; 8];
    let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    if !fds.is_empty() {
        msg.msg_control = control.as_mut_ptr().cast();
        msg.msg_controllen =
            unsafe { libc::CMSG_SPACE(std::mem::size_of_val(fds) as u32) } as usize;
        unsafe {
            let c = libc::CMSG_FIRSTHDR(&msg);
            (*c).cmsg_level = libc::SOL_SOCKET;
            (*c).cmsg_type = libc::SCM_RIGHTS;
            (*c).cmsg_len = libc::CMSG_LEN(std::mem::size_of_val(fds) as u32) as usize;
            std::ptr::copy_nonoverlapping(
                fds.as_ptr(),
                libc::CMSG_DATA(c).cast::<RawFd>(),
                fds.len(),
            );
        }
    }
    let result = unsafe { libc::sendmsg(socket.as_raw_fd(), &msg, libc::MSG_NOSIGNAL) };
    if result < 0 {
        Err(io::Error::last_os_error())
    } else if result as usize != data.len() {
        Err(io::Error::other("partial service control message"))
    } else {
        Ok(())
    }
}
pub fn receive(socket: &UnixDatagram, maximum: usize) -> io::Result<(Vec<u8>, Option<OwnedFd>)> {
    let (data, mut fds) = receive_fds(socket, maximum)?;
    if fds.len() > 1 {
        return Err(io::Error::other(
            "invalid protocol control descriptor count",
        ));
    }
    Ok((data, fds.pop()))
}
pub fn receive_fds(socket: &UnixDatagram, maximum: usize) -> io::Result<(Vec<u8>, Vec<OwnedFd>)> {
    let mut data = vec![0u8; maximum];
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
                break;
            }
            let bytes = (*c).cmsg_len - libc::CMSG_LEN(0) as usize;
            if !bytes.is_multiple_of(size_of::<RawFd>()) {
                invalid = true;
            }
            for i in 0..bytes / size_of::<RawFd>() {
                fds.push(OwnedFd::from_raw_fd(std::ptr::read(
                    libc::CMSG_DATA(c).cast::<RawFd>().add(i),
                )));
            }
            c = libc::CMSG_NXTHDR(&msg, c);
        }
    }
    if invalid || msg.msg_flags & (libc::MSG_TRUNC | libc::MSG_CTRUNC) != 0 || fds.len() > 4 {
        return Err(io::Error::other("invalid protocol control datagram"));
    }
    data.truncate(n as usize);
    Ok((data, fds))
}

#[cfg(test)]
#[path = "tests/channel_tests.rs"]
mod tests;
