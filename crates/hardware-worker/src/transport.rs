#![allow(unsafe_code)]
use crate::message::SocketDomain;
use std::os::fd::{AsRawFd, OwnedFd};
pub(crate) fn stream(
    fd: OwnedFd,
    domain: SocketDomain,
) -> anyhow::Result<firemage_hardware_usbmuxd::Stream> {
    let expected = match domain {
        SocketDomain::Tcp => [libc::AF_INET, libc::AF_INET6],
        SocketDomain::Unix => [libc::AF_UNIX, libc::AF_UNIX],
    };
    let mut actual = 0i32;
    let mut length = std::mem::size_of_val(&actual) as libc::socklen_t;
    anyhow::ensure!(
        unsafe {
            libc::getsockopt(
                fd.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_DOMAIN,
                (&mut actual as *mut i32).cast(),
                &mut length,
            )
        } == 0
            && expected.contains(&actual),
        "hardware transport domain mismatch"
    );
    Ok(match domain {
        SocketDomain::Tcp => {
            let stream = std::net::TcpStream::from(fd);
            stream.set_nonblocking(true)?;
            Box::new(tokio::net::TcpStream::from_std(stream)?)
        }
        SocketDomain::Unix => {
            let stream = std::os::unix::net::UnixStream::from(fd);
            stream.set_nonblocking(true)?;
            Box::new(tokio::net::UnixStream::from_std(stream)?)
        }
    })
}
