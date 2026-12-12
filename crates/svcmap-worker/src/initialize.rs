#![allow(unsafe_code)]
use crate::{WorkerConfig, control::ParentMessage};
use std::{
    io,
    os::{fd::AsRawFd, unix::net::UnixDatagram},
};
/// Bound initialization before launch, including JSON escaping of secret material.
pub fn ensure_initialization_size(config: &WorkerConfig) -> io::Result<()> {
    let size = serde_json::to_vec(&ParentMessage::Initialize(Box::new(config.clone())))
        .map_err(io::Error::other)?
        .len();
    if size > 128 * 1024 {
        return Err(io::Error::other(
            "service TLS material and definition exceed the 128 KiB initialization limit",
        ));
    }
    Ok(())
}
pub(crate) fn socket_buffer(socket: &UnixDatagram) -> io::Result<()> {
    let desired = crate::control::MAX as libc::c_int;
    for option in [libc::SO_SNDBUF, libc::SO_RCVBUF] {
        if unsafe {
            libc::setsockopt(
                socket.as_raw_fd(),
                libc::SOL_SOCKET,
                option,
                (&desired as *const libc::c_int).cast(),
                size_of::<libc::c_int>() as _,
            )
        } != 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    let mut actual = 0 as libc::c_int;
    let mut size = size_of::<libc::c_int>() as libc::socklen_t;
    if unsafe {
        libc::getsockopt(
            socket.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_SNDBUF,
            (&mut actual as *mut libc::c_int).cast(),
            &mut size,
        )
    } != 0
        || actual < (crate::control::MAX + 32) as libc::c_int
    {
        return Err(io::Error::other(
            "service control socket buffer is too small",
        ));
    }
    Ok(())
}
