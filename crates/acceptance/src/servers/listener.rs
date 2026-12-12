//! A TCP accept loop that hands each connection to its own thread until dropped.
#![allow(unsafe_code)]

use std::{
    net::{SocketAddr, SocketAddrV4, TcpListener, TcpStream},
    os::fd::{FromRawFd, OwnedFd},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::JoinHandle,
    time::Duration,
};

pub struct Listener {
    pub address: SocketAddr,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Listener {
    pub fn spawn(
        bind: SocketAddr,
        serve: impl Fn(TcpStream) + Send + Sync + 'static,
    ) -> anyhow::Result<Self> {
        Self::spawn_on(TcpListener::bind(bind)?, serve)
    }

    /// Serves an already bound listener, such as one from [`freebind`].
    pub fn spawn_on(
        listener: TcpListener,
        serve: impl Fn(TcpStream) + Send + Sync + 'static,
    ) -> anyhow::Result<Self> {
        listener.set_nonblocking(true)?;
        let address = listener.local_addr()?;
        let stop = Arc::new(AtomicBool::new(false));
        let serve = Arc::new(serve);
        let thread = {
            let stop = stop.clone();
            std::thread::spawn(move || {
                while !stop.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            let serve = serve.clone();
                            let _ = stream.set_nonblocking(false);
                            let _ = stream.set_read_timeout(Some(Duration::from_secs(60)));
                            std::thread::spawn(move || serve(stream));
                        }
                        Err(_) => std::thread::sleep(Duration::from_millis(20)),
                    }
                }
            })
        };
        Ok(Self {
            address,
            stop,
            thread: Some(thread),
        })
    }

    pub fn port(&self) -> u16 {
        self.address.port()
    }

    /// A TCP echo: every byte read is written back until the peer closes.
    pub fn echo(bind: SocketAddr) -> anyhow::Result<Self> {
        Self::spawn(bind, |stream| {
            if let Ok(mut reader) = stream.try_clone() {
                let mut writer = stream;
                let _ = std::io::copy(&mut reader, &mut writer);
            }
        })
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Binds `address` even before it is assigned to an interface (`IP_FREEBIND`), so a fixture can
/// listen on a gateway address Firemage has yet to configure instead of on every interface.
pub fn freebind(address: SocketAddrV4) -> anyhow::Result<TcpListener> {
    // SAFETY: a new socket owned below, configured and bound with plain libc calls.
    unsafe {
        let fd = libc::socket(libc::AF_INET, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0);
        anyhow::ensure!(fd >= 0, "socket: {}", std::io::Error::last_os_error());
        let socket = OwnedFd::from_raw_fd(fd);
        let one: libc::c_int = 1;
        for option in [libc::IP_FREEBIND, libc::SO_REUSEADDR] {
            let level = if option == libc::IP_FREEBIND {
                libc::SOL_IP
            } else {
                libc::SOL_SOCKET
            };
            let size = std::mem::size_of::<libc::c_int>() as libc::socklen_t;
            let set =
                libc::setsockopt(fd, level, option, (&one as *const libc::c_int).cast(), size);
            anyhow::ensure!(set == 0, "setsockopt: {}", std::io::Error::last_os_error());
        }
        let raw = libc::sockaddr_in {
            sin_family: libc::AF_INET as libc::sa_family_t,
            sin_port: address.port().to_be(),
            sin_addr: libc::in_addr {
                s_addr: u32::from(*address.ip()).to_be(),
            },
            sin_zero: [0; 8],
        };
        let size = std::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t;
        let bound = libc::bind(fd, (&raw as *const libc::sockaddr_in).cast(), size);
        anyhow::ensure!(
            bound == 0,
            "bind {address}: {}",
            std::io::Error::last_os_error()
        );
        anyhow::ensure!(
            libc::listen(fd, 128) == 0,
            "listen: {}",
            std::io::Error::last_os_error()
        );
        Ok(TcpListener::from(socket))
    }
}
