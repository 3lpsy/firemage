#![allow(unsafe_code)]
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::net::{UnixDatagram, UnixStream},
    },
    path::PathBuf,
};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Request {
    pub path: PathBuf,
    pub peer_uid: u32,
    pub uid: u32,
    pub gid: u32,
    pub empty_groups: bool,
}

/// The connector's failure reply. `listener` is the `SO_PEERCRED` uid it saw, for diagnostics
/// only; the parent never decides on it.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Failure {
    pub category: Category,
    pub listener: Option<u32>,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Category {
    Denied,
    Identity,
    Unavailable,
}
impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self.category {
            Category::Denied => "Unix socket access denied",
            Category::Identity => "Unix socket identity changed",
            Category::Unavailable => "Unix socket unavailable",
        })
    }
}
impl std::error::Error for Failure {}

pub fn run_inherited() -> Result<()> {
    ensure!(
        unsafe { libc::geteuid() } != 0,
        "Unix connector requires a non-root identity"
    );
    let socket = unsafe { UnixDatagram::from_raw_fd(3) };
    let (data, fds) = crate::channel::receive(&socket)?;
    ensure!(fds.is_empty(), "invalid Unix connector request");
    let request: Request = serde_json::from_slice(&data)?;
    ensure_identity(&request)?;
    match open(&request) {
        Ok(stream) => crate::channel::send(&socket, b"ok", Some(stream.as_raw_fd()))?,
        Err(error) => {
            let failure = error.downcast::<Failure>().unwrap_or_else(|error| Failure {
                category: if error.to_string() == "Unix socket identity changed" {
                    Category::Identity
                } else if error
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied)
                {
                    Category::Denied
                } else {
                    Category::Unavailable
                },
                listener: None,
            });
            crate::channel::send(&socket, &serde_json::to_vec(&failure)?, None)?;
        }
    }
    Ok(())
}

fn open(request: &Request) -> Result<UnixStream> {
    let leaf = crate::path::pin(&request.path, request.peer_uid)?;
    let stream = UnixStream::connect(format!("/proc/self/fd/{}", leaf.as_raw_fd()))?;
    ensure_peer(&stream, request.peer_uid)?;
    Ok(stream)
}

/// Requires the listener's `SO_PEERCRED` uid; a mismatch reports the uid it found.
pub(crate) fn ensure_peer(stream: &UnixStream, uid: u32) -> Result<()> {
    let listener = listener_uid(stream)?;
    if listener != uid {
        return Err(Failure {
            category: Category::Identity,
            listener: Some(listener),
        }
        .into());
    }
    Ok(())
}

fn listener_uid(stream: &UnixStream) -> Result<u32> {
    let mut cred: libc::ucred = unsafe { std::mem::zeroed() };
    let mut len = size_of_val(&cred) as libc::socklen_t;
    let rc = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut cred as *mut libc::ucred).cast(),
            &mut len,
        )
    };
    ensure!(
        rc == 0 && len as usize == size_of_val(&cred) && cred.pid > 0,
        "Unix socket identity changed"
    );
    Ok(cred.uid)
}

fn ensure_identity(request: &Request) -> Result<()> {
    let (mut real, mut effective, mut saved) = (0, 0, 0);
    ensure!(
        unsafe { libc::getresuid(&mut real, &mut effective, &mut saved) } == 0
            && real == request.uid
            && effective == request.uid
            && saved == request.uid
            && real != 0,
        "Unix connector identity unavailable"
    );
    ensure!(
        unsafe { libc::getresgid(&mut real, &mut effective, &mut saved) } == 0
            && real == request.gid
            && effective == request.gid
            && saved == request.gid
            && real != 0,
        "Unix connector identity unavailable"
    );
    ensure!(
        !request.empty_groups || unsafe { libc::getgroups(0, std::ptr::null_mut()) } == 0,
        "Unix connector retained supplementary groups"
    );
    Ok(())
}
