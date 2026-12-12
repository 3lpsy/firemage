#![allow(unsafe_code)]
use std::{
    io::{self, Read, Write},
    net::{SocketAddr, TcpStream},
    os::{fd::AsRawFd, unix::net::UnixStream},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};
static CONNECTIONS: AtomicUsize = AtomicUsize::new(0);
pub(super) fn serve(
    mut client: UnixStream,
    target: SocketAddr,
    binding: uuid::Uuid,
    cancel: Arc<AtomicBool>,
    _permit: Permit,
) -> io::Result<()> {
    let mut remote = TcpStream::connect_timeout(&target, Duration::from_secs(2))?;
    remote.set_write_timeout(Some(Duration::from_millis(250)))?;
    client.set_write_timeout(Some(Duration::from_millis(250)))?;
    remote.write_all(binding.as_bytes())?;
    let mut bytes = [0u8; 32768];
    while !cancel.load(Ordering::Acquire) {
        let mut polls = [
            libc::pollfd {
                fd: client.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: remote.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        let result = unsafe { libc::poll(polls.as_mut_ptr(), 2, 200) };
        if result < 0 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error);
        }
        for (index, poll) in polls.iter().enumerate() {
            if poll.revents & (libc::POLLERR | libc::POLLNVAL) != 0 {
                return Ok(());
            }
            if poll.revents & (libc::POLLIN | libc::POLLHUP) == 0 {
                continue;
            }
            let size = if index == 0 {
                client.read(&mut bytes)?
            } else {
                remote.read(&mut bytes)?
            };
            if size == 0 {
                return Ok(());
            }
            if index == 0 {
                remote.write_all(&bytes[..size])?;
            } else {
                client.write_all(&bytes[..size])?;
            }
        }
    }
    Ok(())
}
pub(super) struct Permit;
pub(super) fn acquire() -> Option<Permit> {
    CONNECTIONS
        .try_update(Ordering::AcqRel, Ordering::Acquire, |count| {
            (count < 32).then_some(count + 1)
        })
        .ok()
        .map(|_| Permit)
}
impl Drop for Permit {
    fn drop(&mut self) {
        CONNECTIONS.fetch_sub(1, Ordering::AcqRel);
    }
}
