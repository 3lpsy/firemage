use firemage_mount_sync::OperationContext;
use serde::Serialize;
use serde_json::json;
use std::{
    io,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    sync::{Arc, mpsc},
    thread::JoinHandle,
    time::{Duration, Instant},
};

const MAX_RECORD: usize = 16 * 1024;
const INTERVAL: Duration = Duration::from_secs(1);

pub struct Channel(OwnedFd);

impl Channel {
    // Session startup takes ownership of the dedicated descriptor inherited from the driver.
    pub fn inherit(fd: i32) -> io::Result<Self> {
        if fd < 3
            || socket_option(fd, libc::SO_DOMAIN)? != libc::AF_UNIX
            || socket_option(fd, libc::SO_TYPE)? != libc::SOCK_DGRAM
        {
            return Err(io::Error::other(
                "activity fd must be a Unix datagram socket",
            ));
        }
        let mut peer: libc::sockaddr_storage = unsafe { std::mem::zeroed() };
        let mut size = std::mem::size_of_val(&peer) as libc::socklen_t;
        if unsafe {
            libc::getpeername(
                fd,
                (&mut peer as *mut libc::sockaddr_storage).cast(),
                &mut size,
            )
        } != 0
        {
            return Err(io::Error::last_os_error());
        }
        if peer.ss_family as i32 != libc::AF_UNIX {
            return Err(io::Error::other("activity fd must have a Unix peer"));
        }
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
        if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(unsafe { OwnedFd::from_raw_fd(fd) }))
    }

    pub fn duplicate_for_endpoint(&self) -> io::Result<OwnedFd> {
        let fd = unsafe { libc::fcntl(self.0.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 5) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(unsafe { OwnedFd::from_raw_fd(fd) })
    }

    pub fn send(&self, bytes: &[u8]) -> io::Result<bool> {
        if bytes.len() > MAX_RECORD {
            return Err(io::Error::other("activity record exceeds limit"));
        }
        let sent = unsafe {
            libc::send(
                self.0.as_raw_fd(),
                bytes.as_ptr().cast(),
                bytes.len(),
                libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL,
            )
        };
        if sent < 0 {
            let error = io::Error::last_os_error();
            if matches!(
                error.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
            ) {
                return Ok(false);
            }
            return Err(error);
        }
        if sent as usize != bytes.len() {
            return Err(io::Error::other("incomplete activity datagram"));
        }
        Ok(true)
    }
}

fn socket_option(fd: i32, name: i32) -> io::Result<i32> {
    let mut value: i32 = 0;
    let mut size = std::mem::size_of_val(&value) as libc::socklen_t;
    if unsafe {
        libc::getsockopt(
            fd,
            libc::SOL_SOCKET,
            name,
            (&mut value as *mut i32).cast(),
            &mut size,
        )
    } != 0
    {
        return Err(io::Error::last_os_error());
    }
    if size as usize != std::mem::size_of_val(&value) {
        return Err(io::Error::other("invalid activity socket option"));
    }
    Ok(value)
}

#[derive(Default, Serialize)]
pub struct Health {
    pub observations: u64,
    pub sent: u64,
    pub dropped: u64,
    pub error: Option<String>,
}

pub struct Observer {
    stop: mpsc::Sender<()>,
    thread: Option<JoinHandle<Health>>,
}

impl Observer {
    pub fn start(
        channel: Arc<Channel>,
        context: OperationContext,
        request_id: &str,
        attachment: usize,
    ) -> io::Result<Self> {
        let request_id = request_id.to_owned();
        let (stop, receiver) = mpsc::channel();
        let thread = std::thread::Builder::new().spawn(move || {
            let start = Instant::now();
            let mut health = Health::default();
            loop {
                if let Err(error) = observe(
                    &channel,
                    &context,
                    &request_id,
                    attachment,
                    start,
                    &mut health,
                ) {
                    health.error = Some(error.to_string());
                    return health;
                }
                if !matches!(
                    receiver.recv_timeout(INTERVAL),
                    Err(mpsc::RecvTimeoutError::Timeout)
                ) {
                    if let Err(error) = observe(
                        &channel,
                        &context,
                        &request_id,
                        attachment,
                        start,
                        &mut health,
                    ) {
                        health.error = Some(error.to_string());
                    }
                    return health;
                }
            }
        })?;
        Ok(Self {
            stop,
            thread: Some(thread),
        })
    }

    pub fn finish(mut self) -> Health {
        self.join()
    }

    fn join(&mut self) -> Health {
        let _ = self.stop.send(());
        self.thread.take().map_or_else(Health::default, |thread| {
            thread.join().unwrap_or_else(|_| Health {
                error: Some("activity observer panicked".into()),
                ..Health::default()
            })
        })
    }
}

impl Drop for Observer {
    fn drop(&mut self) {
        self.join();
    }
}

fn observe(
    channel: &Channel,
    context: &OperationContext,
    request_id: &str,
    attachment: usize,
    start: Instant,
    health: &mut Health,
) -> io::Result<()> {
    health.observations += 1;
    let activity = context.activity()?;
    let record = json!({
        "schema": 1, "type": "activity", "request_id": request_id, "attachment": attachment,
        "sequence": health.observations, "elapsed_ns": start.elapsed().as_nanos().min(u64::MAX as u128) as u64,
        "activity": activity,
    });
    let bytes = serde_json::to_vec(&record).map_err(io::Error::other)?;
    if channel.send(&bytes)? {
        health.sent += 1;
    } else {
        health.dropped += 1;
    }
    Ok(())
}

#[cfg(test)]
#[path = "tests/progress_tests.rs"]
mod tests;
