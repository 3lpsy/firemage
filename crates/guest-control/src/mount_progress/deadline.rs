#![allow(unsafe_code)]
use std::{
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{ffi::OsStrExt, net::UnixStream},
    },
    path::Path,
    time::{Duration, Instant},
};

pub(super) const REQUEST_DEADLINE: Duration = Duration::from_secs(2);

/// One absolute budget covers the header, body and reply, including partial reads.
pub(crate) struct Socket {
    stream: UnixStream,
    deadline: Instant,
}

impl Socket {
    pub(crate) fn from_file(file: std::fs::File, budget: Duration) -> io::Result<Self> {
        Self::new(UnixStream::from(std::os::fd::OwnedFd::from(file)), budget)
    }
    pub(crate) fn into_file(self) -> io::Result<std::fs::File> {
        self.stream.set_nonblocking(false)?;
        Ok(std::fs::File::from(std::os::fd::OwnedFd::from(self.stream)))
    }
    pub(super) fn new(stream: UnixStream, budget: Duration) -> io::Result<Self> {
        stream.set_nonblocking(true)?;
        Ok(Self {
            stream,
            deadline: Instant::now() + budget,
        })
    }

    pub(super) fn connect(path: &Path, budget: Duration) -> io::Result<Self> {
        let fd = unsafe {
            libc::socket(
                libc::AF_UNIX,
                libc::SOCK_STREAM | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK,
                0,
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let stream = unsafe { UnixStream::from_raw_fd(fd) };
        let socket = Self::new(stream, budget)?;
        let name = path.as_os_str().as_bytes();
        let mut address: libc::sockaddr_un = unsafe { std::mem::zeroed() };
        if name.is_empty() || name.len() >= address.sun_path.len() || name.contains(&0) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid status socket path",
            ));
        }
        address.sun_family = libc::AF_UNIX as _;
        for (output, input) in address.sun_path.iter_mut().zip(name) {
            *output = *input as _;
        }
        let length = std::mem::offset_of!(libc::sockaddr_un, sun_path) + name.len() + 1;
        if unsafe {
            libc::connect(
                fd,
                (&address as *const libc::sockaddr_un).cast(),
                length as _,
            )
        } < 0
        {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(libc::EINPROGRESS) {
                return Err(error);
            }
            socket.wait(libc::POLLOUT)?;
            let mut error = 0i32;
            let mut length = std::mem::size_of_val(&error) as libc::socklen_t;
            if unsafe {
                libc::getsockopt(
                    fd,
                    libc::SOL_SOCKET,
                    libc::SO_ERROR,
                    (&mut error as *mut i32).cast(),
                    &mut length,
                )
            } < 0
            {
                return Err(io::Error::last_os_error());
            }
            if error != 0 {
                return Err(io::Error::from_raw_os_error(error));
            }
        }
        Ok(socket)
    }

    fn wait(&self, event: i16) -> io::Result<()> {
        loop {
            let remaining = self.deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "mount status deadline expired",
                ));
            }
            let mut descriptor = libc::pollfd {
                fd: self.stream.as_raw_fd(),
                events: event,
                revents: 0,
            };
            let milliseconds = remaining
                .as_millis()
                .saturating_add(1)
                .min(i32::MAX as u128) as i32;
            let result = unsafe { libc::poll(&mut descriptor, 1, milliseconds) };
            if result > 0 {
                return Ok(());
            }
            if result == 0 {
                continue;
            }
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error);
            }
        }
    }
}

impl Read for Socket {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        loop {
            self.wait(libc::POLLIN)?;
            match self.stream.read(buffer) {
                Err(error)
                    if error.kind() == io::ErrorKind::WouldBlock
                        || error.kind() == io::ErrorKind::Interrupted => {}
                result => return result,
            }
        }
    }
}

impl Write for Socket {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        loop {
            self.wait(libc::POLLOUT)?;
            match self.stream.write(buffer) {
                Err(error)
                    if error.kind() == io::ErrorKind::WouldBlock
                        || error.kind() == io::ErrorKind::Interrupted => {}
                result => return result,
            }
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
