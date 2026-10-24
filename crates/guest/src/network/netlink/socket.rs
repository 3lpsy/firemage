use super::codec::{self, Reply};
use std::{
    io,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    time::{Duration, Instant},
};

pub(in crate::network) struct RouteSocket {
    fd: OwnedFd,
    sequence: u32,
    deadline: Instant,
}

impl RouteSocket {
    pub(in crate::network) fn open() -> io::Result<Self> {
        let fd = unsafe {
            libc::socket(
                libc::AF_NETLINK,
                libc::SOCK_RAW | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK,
                libc::NETLINK_ROUTE,
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let fd = unsafe { OwnedFd::from_raw_fd(fd) };
        let address = kernel_address();
        if unsafe {
            libc::bind(
                fd.as_raw_fd(),
                (&address as *const libc::sockaddr_nl).cast(),
                std::mem::size_of_val(&address) as _,
            )
        } < 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(Self {
            fd,
            sequence: 0,
            deadline: Instant::now() + Duration::from_secs(10),
        })
    }

    pub(in crate::network) fn replace(&mut self, kind: u16, payload: &[u8]) -> io::Result<()> {
        self.change(kind, 0x100 | 0x400, payload)
    }

    pub(in crate::network) fn change(
        &mut self,
        kind: u16,
        flags: u16,
        payload: &[u8],
    ) -> io::Result<()> {
        self.exchange(kind, flags | 1 | 4, payload, None)
            .map(|_| ())
    }

    pub(super) fn dump(&mut self, kind: u16, length: usize) -> io::Result<Vec<Vec<u8>>> {
        self.exchange(kind, 0x300 | 1, &vec![0; length], Some(kind - 2))
    }

    fn exchange(
        &mut self,
        kind: u16,
        flags: u16,
        payload: &[u8],
        expected: Option<u16>,
    ) -> io::Result<Vec<Vec<u8>>> {
        self.sequence = self
            .sequence
            .checked_add(1)
            .ok_or_else(|| io::Error::other("too many network operations"))?;
        let message = codec::request(kind, flags, self.sequence, payload);
        let address = kernel_address();
        loop {
            self.wait(libc::POLLOUT)?;
            let sent = unsafe {
                libc::sendto(
                    self.fd.as_raw_fd(),
                    message.as_ptr().cast(),
                    message.len(),
                    0,
                    (&address as *const libc::sockaddr_nl).cast(),
                    std::mem::size_of_val(&address) as _,
                )
            };
            if sent < 0 {
                let error = io::Error::last_os_error();
                if matches!(
                    error.kind(),
                    io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
                ) {
                    continue;
                }
                return Err(error);
            }
            if sent as usize != message.len() {
                return Err(io::Error::other("short network request"));
            }
            break;
        }
        let mut reply = Reply::new(self.sequence, expected);
        let mut bytes = vec![0; 64 * 1024];
        loop {
            self.wait(libc::POLLIN)?;
            let mut peer = kernel_address();
            let mut peer_length = std::mem::size_of_val(&peer) as libc::socklen_t;
            let received = unsafe {
                libc::recvfrom(
                    self.fd.as_raw_fd(),
                    bytes.as_mut_ptr().cast(),
                    bytes.len(),
                    libc::MSG_TRUNC,
                    (&mut peer as *mut libc::sockaddr_nl).cast(),
                    &mut peer_length,
                )
            };
            if received < 0 {
                let error = io::Error::last_os_error();
                if matches!(
                    error.kind(),
                    io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
                ) {
                    continue;
                }
                return Err(error);
            }
            if received == 0 || received as usize > bytes.len() {
                return Err(codec::invalid("empty or truncated network datagram"));
            }
            if peer_length as usize != std::mem::size_of_val(&peer)
                || peer.nl_family != libc::AF_NETLINK as libc::sa_family_t
                || peer.nl_pid != 0
                || peer.nl_groups != 0
            {
                return Err(codec::invalid(
                    "network response did not come from the kernel",
                ));
            }
            if reply.decode(&bytes[..received as usize])? {
                return Ok(reply.messages);
            }
        }
    }

    fn wait(&self, events: libc::c_short) -> io::Result<()> {
        loop {
            let remaining = self
                .deadline
                .checked_duration_since(Instant::now())
                .ok_or_else(|| {
                    io::Error::new(io::ErrorKind::TimedOut, "guest network setup timed out")
                })?;
            let mut descriptor = libc::pollfd {
                fd: self.fd.as_raw_fd(),
                events,
                revents: 0,
            };
            let ready = unsafe {
                libc::poll(
                    &mut descriptor,
                    1,
                    remaining.as_millis().clamp(1, 10_000) as _,
                )
            };
            if ready < 0 {
                let error = io::Error::last_os_error();
                if error.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(error);
            }
            if ready > 0 && descriptor.revents & (events | libc::POLLERR) != 0 {
                return Ok(());
            }
            if descriptor.revents & (libc::POLLNVAL | libc::POLLHUP) != 0 {
                return Err(io::Error::other("guest network socket closed"));
            }
        }
    }
}

fn kernel_address() -> libc::sockaddr_nl {
    let mut address: libc::sockaddr_nl = unsafe { std::mem::zeroed() };
    address.nl_family = libc::AF_NETLINK as _;
    address
}
