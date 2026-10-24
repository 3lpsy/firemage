use std::{
    io,
    os::{
        fd::{OwnedFd, RawFd},
        unix::net::UnixDatagram,
    },
};
use tokio::io::unix::AsyncFd;

pub struct Channel(AsyncFd<UnixDatagram>);
impl Channel {
    pub fn new(socket: UnixDatagram) -> io::Result<Self> {
        socket.set_nonblocking(true)?;
        Ok(Self(AsyncFd::new(socket)?))
    }
    pub async fn send(&self, bytes: &[u8], fd: Option<RawFd>) -> io::Result<()> {
        self.send_fds(bytes, &fd.into_iter().collect::<Vec<_>>())
            .await
    }
    pub async fn send_fds(&self, bytes: &[u8], fds: &[RawFd]) -> io::Result<()> {
        loop {
            let mut ready = self.0.writable().await?;
            match ready.try_io(|socket| {
                firemage_worker_sandbox::channel::send_fds(socket.get_ref(), bytes, fds)
            }) {
                Ok(value) => return value,
                Err(_) => continue,
            }
        }
    }
    pub async fn receive_fds(&self) -> io::Result<(Vec<u8>, Vec<OwnedFd>)> {
        loop {
            let mut ready = self.0.readable().await?;
            match ready.try_io(|socket| {
                firemage_worker_sandbox::channel::receive_fds(socket.get_ref(), 4096)
            }) {
                Ok(value) => return value,
                Err(_) => continue,
            }
        }
    }
    pub async fn receive(&self) -> io::Result<(Vec<u8>, Option<OwnedFd>)> {
        loop {
            let mut ready = self.0.readable().await?;
            match ready
                .try_io(|socket| firemage_worker_sandbox::channel::receive(socket.get_ref(), 4096))
            {
                Ok(value) => return value,
                Err(_) => continue,
            }
        }
    }
}
