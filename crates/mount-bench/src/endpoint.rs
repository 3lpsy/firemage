#![allow(unsafe_code)]
use crate::{config::Config, progress::Channel};
use firemage_mount_fs::FilesystemEndpoint;
use firemage_mount_protocol::RemoteEndpoint;
use firemage_mount_sync::Endpoint;
use std::{
    io,
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{net::UnixStream, process::CommandExt},
    },
    path::Path,
    process::{Child, Command, Stdio},
    sync::Arc,
    time::Duration,
};

pub fn filesystem(config: &Config, path: &Path) -> io::Result<FilesystemEndpoint> {
    FilesystemEndpoint::open(path, config.limits.clone(), config.permissions.clone())?
        .with_filters(&config.include, &config.ignore)?
        .with_root_identity()
}
pub fn timeout(stream: &UnixStream, value: Option<Duration>) -> io::Result<()> {
    stream.set_read_timeout(value)?;
    stream.set_write_timeout(value)
}

pub enum Guest {
    Local(Box<FilesystemEndpoint>),
    Remote(Box<RemoteEndpoint<UnixStream>>),
}
impl Guest {
    pub fn endpoint_mut(&mut self) -> &mut dyn Endpoint {
        match self {
            Self::Local(endpoint) => endpoint.as_mut(),
            Self::Remote(endpoint) => endpoint.as_mut(),
        }
    }
    pub fn is_reconnect_required(&self) -> bool {
        matches!(self, Self::Remote(endpoint) if endpoint.is_reconnect_required())
    }
}

pub struct Peer {
    pub child: Child,
}
impl Peer {
    pub fn spawn(
        config_path: &Path,
        index: usize,
        activity: Option<&Channel>,
    ) -> io::Result<(Self, UnixStream)> {
        let (local, remote) = UnixStream::pair()?;
        let fd = remote.as_raw_fd();
        let timing = activity.map(Channel::duplicate_for_endpoint).transpose()?;
        let timing_fd = timing.as_ref().map(AsRawFd::as_raw_fd);
        let parent = unsafe { libc::getpid() };
        let mut command = Command::new(std::env::current_exe()?);
        command
            .arg("--endpoint")
            .arg(config_path)
            .arg(index.to_string())
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit());
        // Explicit protocol/diagnostic sockets survive exec; the endpoint dies with its parent.
        unsafe {
            command.pre_exec(move || {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) < 0
                    || libc::dup2(fd, 3) < 0
                    || libc::fcntl(3, libc::F_SETFD, 0) < 0
                {
                    return Err(io::Error::last_os_error());
                }
                if let Some(timing_fd) = timing_fd
                    && (libc::dup2(timing_fd, 4) < 0 || libc::fcntl(4, libc::F_SETFD, 0) < 0)
                {
                    return Err(io::Error::last_os_error());
                }
                if libc::getppid() != parent {
                    return Err(io::Error::other("benchmark parent exited"));
                }
                Ok(())
            });
        }
        let child = command.spawn()?;
        drop(remote);
        Ok((Self { child }, local))
    }
}
impl Drop for Peer {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
    }
}

pub fn connect(
    config: &Config,
    path: &Path,
    index: usize,
    activity: Option<&Channel>,
) -> io::Result<(Peer, Guest)> {
    config.guest(index)?;
    let (peer, socket) = Peer::spawn(path, index, activity.filter(|_| config.batch_timing))?;
    let remote = RemoteEndpoint::connect_with_timeout(
        socket,
        format!("guest-{index}"),
        1,
        config.limits.clone(),
        timeout,
    )?;
    Ok((peer, Guest::Remote(Box::new(remote))))
}

pub fn serve(config: Config, index: usize) -> io::Result<()> {
    let directory = config.guest(index)?;
    let _timing = if config.batch_timing {
        Some(crate::timing::Reporter::start(
            Arc::new(Channel::inherit(4)?),
            Some(index),
        )?)
    } else {
        None
    };
    let endpoint = filesystem(&config, &directory)?;
    let socket = unsafe { UnixStream::from_raw_fd(3) };
    firemage_mount_protocol::serve_with_timeout(
        socket,
        config.limits,
        |id, epoch| {
            if id != format!("guest-{index}") || epoch == 0 {
                return Err(io::Error::other("invalid benchmark binding"));
            }
            Ok(Box::new(endpoint))
        },
        |_| Ok(false),
        timeout,
    )
}
