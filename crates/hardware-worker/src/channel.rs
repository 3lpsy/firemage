#![allow(unsafe_code)]
use serde::{Serialize, de::DeserializeOwned};
use std::{
    io,
    os::{
        fd::{AsRawFd, OwnedFd, RawFd},
        unix::net::UnixDatagram,
    },
};
use tokio::io::unix::AsyncFd;

pub struct Channel(AsyncFd<UnixDatagram>);
impl Channel {
    pub fn new(socket: UnixDatagram) -> io::Result<Self> {
        if unsafe { libc::fcntl(socket.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) } < 0 {
            return Err(io::Error::last_os_error());
        }
        socket.set_nonblocking(true)?;
        Ok(Self(AsyncFd::new(socket)?))
    }
    pub fn try_send<T: Serialize>(&self, value: &T) -> io::Result<()> {
        let bytes = serde_json::to_vec(value).map_err(io::Error::other)?;
        if bytes.len() > 16384 {
            return Err(io::Error::other("hardware control limit exceeded"));
        }
        firemage_worker_sandbox::channel::send(self.0.get_ref(), &bytes, None)
    }
    pub async fn send<T: Serialize>(&self, value: &T, fd: Option<RawFd>) -> io::Result<()> {
        let bytes = serde_json::to_vec(value).map_err(io::Error::other)?;
        if bytes.len() > 16384 {
            return Err(io::Error::other("hardware control limit exceeded"));
        }
        loop {
            let mut ready = self.0.writable().await?;
            match ready
                .try_io(|inner| firemage_worker_sandbox::channel::send(inner.get_ref(), &bytes, fd))
            {
                Ok(result) => return result,
                Err(_) => continue,
            }
        }
    }
    pub async fn receive<T: DeserializeOwned>(&self) -> io::Result<(T, Option<OwnedFd>)> {
        loop {
            let mut ready = self.0.readable().await?;
            match ready
                .try_io(|inner| firemage_worker_sandbox::channel::receive(inner.get_ref(), 16384))
            {
                Ok(result) => {
                    let (bytes, fd) = result?;
                    return Ok((
                        serde_json::from_slice(&bytes).map_err(io::Error::other)?,
                        fd,
                    ));
                }
                Err(_) => continue,
            }
        }
    }
}
