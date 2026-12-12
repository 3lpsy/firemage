#![allow(unsafe_code)]
use crate::config::{Config, Mode};
use serde::{Deserialize, Serialize};
use std::{io, path::PathBuf};

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Fault {
    pub point: String,
    pub occurrence: u64,
    pub socket_path: PathBuf,
}
impl Fault {
    pub fn ensure_valid(&self, config: &Config) -> io::Result<()> {
        if config.mode == Mode::Worker
            || !(1..=1_000_000).contains(&self.occurrence)
            || self.socket_path != config.root.join("fault.sock")
        {
            return Err(io::Error::other(
                "fault observer requires direct mode and private root/fault.sock",
            ));
        }
        if !points().contains(&self.point.as_str()) {
            return Err(io::Error::other("fault point unavailable in this build"));
        }
        Ok(())
    }
}
pub fn points() -> &'static [&'static str] {
    #[cfg(feature = "benchmark-faults")]
    {
        firemage_mount_sync::benchmark::POINTS
    }
    #[cfg(not(feature = "benchmark-faults"))]
    {
        &[]
    }
}
pub fn install(config: &Config) -> io::Result<()> {
    let Some(fault) = &config.fault else {
        return Ok(());
    };
    fault.ensure_valid(config)?;
    #[cfg(feature = "benchmark-faults")]
    {
        use std::{
            fs::OpenOptions,
            os::{
                fd::AsRawFd,
                unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt},
            },
            time::Duration,
        };
        let metadata = std::fs::symlink_metadata(&fault.socket_path)?;
        if !metadata.file_type().is_socket() || metadata.uid() != unsafe { libc::geteuid() } {
            return Err(io::Error::other(
                "fault observer must be an owned private socket",
            ));
        }
        let directory = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(&config.root)?;
        let socket = connect(&format!(
            "/proc/self/fd/{}/fault.sock",
            directory.as_raw_fd()
        ))?;
        firemage_mount_sync::benchmark::install(
            socket,
            &fault.point,
            fault.occurrence,
            Duration::from_secs(30),
        )?;
    }
    Ok(())
}

#[cfg(feature = "benchmark-faults")]
fn connect(path: &str) -> io::Result<std::os::unix::net::UnixStream> {
    use std::{
        os::{
            fd::{AsRawFd, FromRawFd},
            unix::net::UnixStream,
        },
        time::{Duration, Instant},
    };
    let mut address: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    if path.len() >= address.sun_path.len() {
        return Err(io::Error::other("fault socket path is too long"));
    }
    address.sun_family = libc::AF_UNIX as _;
    for (target, byte) in address.sun_path.iter_mut().zip(path.bytes()) {
        *target = byte as _;
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let fd = unsafe {
            libc::socket(
                libc::AF_UNIX,
                libc::SOCK_STREAM | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
                0,
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let stream = unsafe { UnixStream::from_raw_fd(fd) };
        if unsafe {
            libc::connect(
                stream.as_raw_fd(),
                (&address as *const libc::sockaddr_un).cast(),
                std::mem::size_of_val(&address) as _,
            )
        } == 0
        {
            stream.set_nonblocking(false)?;
            return Ok(stream);
        }
        let error = io::Error::last_os_error();
        if !matches!(
            error.raw_os_error(),
            Some(libc::EAGAIN | libc::EINPROGRESS | libc::EINTR)
        ) {
            return Err(error);
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "fault observer connection timed out",
            ));
        }
        drop(stream);
        std::thread::sleep(Duration::from_millis(10));
    }
}
