use std::{
    io,
    net::SocketAddr,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
};

pub(crate) fn mark_udp_service(socket: &impl AsRawFd, ipv6: bool) -> io::Result<u32> {
    let mark = u32::from_ne_bytes(uuid::Uuid::new_v4().as_bytes()[..4].try_into().unwrap()).max(1);
    let (level, option) = if ipv6 {
        (libc::SOL_IPV6, libc::IPV6_TRANSPARENT)
    } else {
        (libc::SOL_IP, libc::IP_TRANSPARENT)
    };
    for (level, option, value) in [
        (level, option, 1u32),
        (libc::SOL_SOCKET, libc::SO_MARK, mark),
    ] {
        if unsafe {
            libc::setsockopt(
                socket.as_raw_fd(),
                level,
                option,
                (&value as *const u32).cast(),
                std::mem::size_of::<u32>() as _,
            )
        } != 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(mark)
}

pub(super) fn set_ipv6_only(socket: &impl AsRawFd) -> io::Result<()> {
    let value: libc::c_int = 1;
    let result = unsafe {
        libc::setsockopt(
            socket.as_raw_fd(),
            libc::IPPROTO_IPV6,
            libc::IPV6_V6ONLY,
            (&value as *const libc::c_int).cast(),
            std::mem::size_of_val(&value) as libc::socklen_t,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

pub(super) fn bind_udp(address: SocketAddr) -> io::Result<tokio::net::UdpSocket> {
    if address.is_ipv4() {
        let socket = std::net::UdpSocket::bind(address)?;
        socket.set_nonblocking(true)?;
        return tokio::net::UdpSocket::from_std(socket);
    }
    let fd = unsafe {
        libc::socket(
            libc::AF_INET6,
            libc::SOCK_DGRAM | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
            0,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    set_ipv6_only(&fd)?;
    let SocketAddr::V6(address) = address else {
        unreachable!()
    };
    let raw = libc::sockaddr_in6 {
        sin6_family: libc::AF_INET6 as _,
        sin6_port: address.port().to_be(),
        sin6_flowinfo: address.flowinfo(),
        sin6_scope_id: address.scope_id(),
        sin6_addr: libc::in6_addr {
            s6_addr: address.ip().octets(),
        },
    };
    if unsafe {
        libc::bind(
            fd.as_raw_fd(),
            (&raw as *const libc::sockaddr_in6).cast(),
            std::mem::size_of_val(&raw) as _,
        )
    } != 0
    {
        return Err(io::Error::last_os_error());
    }
    tokio::net::UdpSocket::from_std(std::net::UdpSocket::from(fd))
}

pub(super) fn bind_tcp(address: SocketAddr) -> io::Result<std::net::TcpListener> {
    let socket = if address.is_ipv4() {
        tokio::net::TcpSocket::new_v4()?
    } else {
        tokio::net::TcpSocket::new_v6()?
    };
    socket.set_reuseaddr(true)?;
    if address.is_ipv6() {
        set_ipv6_only(&socket)?;
    }
    socket.bind(address)?;
    socket.listen(128)?.into_std()
}

#[cfg(test)]
#[path = "tests/socket_tests.rs"]
mod tests;
