use std::{
    fs::File,
    io, mem,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

/// Handshakes, lists and kills; attached sockets belong to session owners and are bounded by
/// the session limit instead.
const MAX_CONNECTIONS: usize = 16;

pub fn serve(port: u32, registry: Arc<crate::session::Registry>) -> io::Result<()> {
    ensure_pidfd()?;
    let mut busy = Vec::new();
    firemage_guest_protocol::write_frame(
        &mut busy,
        &firemage_guest_protocol::ServerMessage::Error {
            message: "guest helper is busy; try again".into(),
        },
    )?;
    serve_with(
        port,
        "web-shell",
        MAX_CONNECTIONS,
        Some(busy),
        crate::session::handler(registry),
    )
}

/// Accepts host connections on `port`, one thread each, at most `max_connections` at a time; a
/// connection over the cap gets `busy` (when set) and is closed.
pub fn serve_with(
    port: u32,
    name: &'static str,
    max_connections: usize,
    busy: Option<Vec<u8>>,
    handler: impl Fn(File, Permit) -> io::Result<()> + Send + Sync + 'static,
) -> io::Result<()> {
    Listener::bind(port, max_connections)?.serve(name, busy, handler)
}

pub(crate) struct Listener {
    socket: OwnedFd,
    max_connections: usize,
}

impl Listener {
    pub(crate) fn bind(port: u32, max_connections: usize) -> io::Result<Self> {
        // CLOEXEC prevents shells from inheriting the listening socket.
        let fd = unsafe { libc::socket(libc::AF_VSOCK, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let listener = unsafe { OwnedFd::from_raw_fd(fd) };
        let mut address: libc::sockaddr_vm = unsafe { mem::zeroed() };
        address.svm_family = libc::AF_VSOCK as _;
        address.svm_cid = libc::VMADDR_CID_ANY;
        address.svm_port = port;
        if unsafe {
            libc::bind(
                listener.as_raw_fd(),
                (&address as *const libc::sockaddr_vm).cast(),
                mem::size_of_val(&address) as _,
            )
        } < 0
            || unsafe { libc::listen(listener.as_raw_fd(), max_connections as _) } < 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(Self {
            socket: listener,
            max_connections,
        })
    }

    pub(crate) fn serve(
        self,
        name: &'static str,
        busy: Option<Vec<u8>>,
        handler: impl Fn(File, Permit) -> io::Result<()> + Send + Sync + 'static,
    ) -> io::Result<()> {
        let listener = self.socket;
        let max_connections = self.max_connections;
        let handler = Arc::new(handler);
        let sessions = Arc::new(AtomicUsize::new(0));
        loop {
            let mut peer: libc::sockaddr_vm = unsafe { mem::zeroed() };
            let mut length = mem::size_of_val(&peer) as libc::socklen_t;
            let fd = unsafe {
                libc::accept4(
                    listener.as_raw_fd(),
                    (&mut peer as *mut libc::sockaddr_vm).cast(),
                    &mut length,
                    libc::SOCK_CLOEXEC,
                )
            };
            if fd < 0 {
                let error = io::Error::last_os_error();
                if error.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(error);
            }
            let mut socket = unsafe { File::from_raw_fd(fd) };
            if !is_host_peer(peer.svm_family, peer.svm_cid) {
                continue;
            }
            if sessions.load(Ordering::Acquire) >= max_connections {
                if let Some(busy) = &busy {
                    use std::io::Write;
                    let _ = crate::session::nonblocking(&socket).and_then(|()| socket.write(busy));
                }
                continue;
            }
            sessions.fetch_add(1, Ordering::AcqRel);
            let active = sessions.clone();
            let handler = handler.clone();
            if let Err(error) = std::thread::Builder::new()
                .name(name.into())
                .spawn(move || {
                    if let Err(error) = handler(socket, Permit(Some(active))) {
                        eprintln!("{name} session: {error}");
                    }
                })
            {
                sessions.fetch_sub(1, Ordering::AcqRel);
                eprintln!("{name} thread: {error}");
            }
        }
    }
}

pub(crate) fn ensure_pidfd() -> io::Result<()> {
    if unsafe { libc::signal(libc::SIGCHLD, libc::SIG_DFL) } == libc::SIG_ERR {
        return Err(io::Error::last_os_error());
    }
    let probe = unsafe { libc::syscall(libc::SYS_pidfd_open, libc::getpid(), 0) };
    if probe < 0 {
        return Err(io::Error::other("terminal requires pidfd_open support"));
    }
    drop(unsafe { OwnedFd::from_raw_fd(probe as i32) });
    Ok(())
}

fn is_host_peer(family: libc::sa_family_t, cid: u32) -> bool {
    family == libc::AF_VSOCK as libc::sa_family_t && cid == libc::VMADDR_CID_HOST
}

/// Holds a connection slot; a handler may drop it early once it no longer counts.
pub struct Permit(Option<Arc<AtomicUsize>>);

impl Permit {
    #[cfg(test)]
    pub fn unlimited() -> Self {
        Self(None)
    }
}

impl Drop for Permit {
    fn drop(&mut self) {
        if let Some(count) = self.0.take() {
            count.fetch_sub(1, Ordering::AcqRel);
        }
    }
}

#[cfg(test)]
#[path = "tests/listener_tests.rs"]
mod tests;
