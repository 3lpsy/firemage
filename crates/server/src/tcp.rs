#![allow(unsafe_code)]
use std::{io, net::SocketAddr, os::fd::AsRawFd};
use tokio::net::{TcpListener, TcpSocket};

/// Management wildcard IPv6 serves both families; concrete IPv6 binds remain IPv6-only.
pub(crate) fn bind(address: SocketAddr) -> io::Result<TcpListener> {
    let address = SocketAddr::new(address.ip().to_canonical(), address.port());
    let socket = if address.is_ipv6() {
        TcpSocket::new_v6()?
    } else {
        TcpSocket::new_v4()?
    };
    socket.set_reuseaddr(true)?;
    if address.is_ipv6() {
        let only: libc::c_int = i32::from(!address.ip().is_unspecified());
        if unsafe {
            libc::setsockopt(
                socket.as_raw_fd(),
                libc::IPPROTO_IPV6,
                libc::IPV6_V6ONLY,
                (&only as *const libc::c_int).cast(),
                std::mem::size_of_val(&only) as _,
            )
        } != 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    socket.bind(address)?;
    socket.listen(128)
}
