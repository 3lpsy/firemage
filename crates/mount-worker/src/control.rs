#![allow(unsafe_code)]
use firemage_mount_protocol::BarrierAction;
use firemage_mount_types::{Direction, MountDefinition, Revision};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::net::UnixDatagram;

#[derive(Serialize, Deserialize)]
pub(crate) enum Command {
    Initialize {
        definition: Box<MountDefinition>,
        pending_ignores: Vec<firemage_mount_types::MountFilter>,
        local_root: Option<Vec<u8>>,
        audit_seconds: u64,
    },
    Source {
        binding: String,
        epoch: u64,
        /// Remote directories report an identity; a different one needs `rebind`.
        #[serde(default)]
        identity: Option<String>,
        #[serde(default)]
        rebind: bool,
    },
    DisconnectSource {
        epoch: u64,
    },
    ServeEndpoint {
        binding: String,
        epoch: u64,
    },
    Attach {
        id: String,
        #[serde(default)]
        generation: u64,
        binding: String,
        epoch: u64,
        direction: Direction,
    },
    AdmitAttach {
        id: String,
        generation: u64,
        binding: String,
        epoch: u64,
        direction: Direction,
        blocking: bool,
    },
    Sync {
        id: String,
        restore: bool,
    },
    /// Freezes the workload and syncs; any failure thaws it again.
    FreezeSync {
        id: String,
    },
    Forget {
        id: String,
    },
    Retain {
        ids: Vec<String>,
    },
    RenewGeneration {
        id: String,
        previous: u64,
        generation: u64,
    },
    Barrier {
        id: String,
        action: BarrierAction,
    },
    Detach {
        id: String,
    },
    StartSync {
        id: String,
        restore: bool,
        operation: firemage_mount_types::SyncOperation,
        blocking: bool,
        timeout_ms: u64,
    },
    PollSync {
        operation_id: String,
    },
    AcknowledgeSync {
        operation_id: String,
    },
    CancelSync {
        operation_id: String,
    },
    #[serde(rename = "PollCommand")]
    PollResult {
        key: String,
    },
    PollAdmission {
        key: String,
    },
    WatchDiagnostics {
        id: String,
        watch: firemage_mount_types::MountIssueWatch,
    },
    Status,
    Shutdown,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AttachmentState {
    InitialActive,
    Live,
    Retrying,
    Disconnected,
    Failed,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WorkerStatus {
    #[serde(default)]
    pub active_attachment: Option<String>,
    #[serde(default)]
    pub activity: Option<firemage_mount_types::SyncActivity>,
    #[serde(default)]
    pub diagnostics:
        std::collections::BTreeMap<String, firemage_mount_types::MountDiagnosticSnapshot>,
    pub revision: Revision,
    pub attachments: usize,
    pub source_connected: bool,
    pub source_failed: bool,
    pub source_epoch: u64,
    pub failed_attachments: Vec<String>,
    #[serde(default)]
    pub attachment_states: std::collections::BTreeMap<String, AttachmentState>,
    #[serde(default)]
    pub attachment_errors: std::collections::BTreeMap<String, String>,
    pub error: Option<String>,
}
#[derive(Serialize, Deserialize)]
pub(crate) enum Reply {
    Deferred(crate::AdmissionReason),
    Admitted { key: String },
    Operation(Option<crate::SyncResult>),
    Command(Option<crate::CommandResult>),
    Done,
    Yielded,
    Revision(Revision),
    Frozen(bool),
    Status(Box<WorkerStatus>),
    Error(String),
    Failed(crate::WorkerFailure),
}

const MAX: usize = 256 * 1024;
pub(crate) fn send<T: Serialize>(
    socket: &UnixDatagram,
    message: &T,
    fd: Option<RawFd>,
) -> io::Result<()> {
    let data = serde_json::to_vec(message).map_err(io::Error::other)?;
    if data.len() > MAX {
        return Err(io::Error::other("mount supervisor message too large"));
    }
    let mut iov = libc::iovec {
        iov_base: data.as_ptr() as *mut _,
        iov_len: data.len(),
    };
    let mut storage = [0usize; 8];
    let mut header: libc::msghdr = unsafe { std::mem::zeroed() };
    header.msg_iov = &mut iov;
    header.msg_iovlen = 1;
    if let Some(fd) = fd {
        header.msg_control = storage.as_mut_ptr().cast();
        header.msg_controllen =
            unsafe { libc::CMSG_SPACE(std::mem::size_of::<RawFd>() as u32) } as usize;
        unsafe {
            let cmsg = libc::CMSG_FIRSTHDR(&header);
            (*cmsg).cmsg_level = libc::SOL_SOCKET;
            (*cmsg).cmsg_type = libc::SCM_RIGHTS;
            (*cmsg).cmsg_len = libc::CMSG_LEN(std::mem::size_of::<RawFd>() as u32) as usize;
            std::ptr::write(libc::CMSG_DATA(cmsg).cast::<RawFd>(), fd);
        }
    }
    let n = unsafe { libc::sendmsg(socket.as_raw_fd(), &header, libc::MSG_NOSIGNAL) };
    if n < 0 {
        Err(io::Error::last_os_error())
    } else if n as usize != data.len() {
        Err(io::Error::other("partial mount supervisor message"))
    } else {
        Ok(())
    }
}

pub(crate) fn receive<T: DeserializeOwned>(
    socket: &UnixDatagram,
) -> io::Result<(T, Option<OwnedFd>)> {
    let mut data = vec![0u8; MAX];
    let mut control = [0usize; 16];
    let mut iov = libc::iovec {
        iov_base: data.as_mut_ptr().cast(),
        iov_len: data.len(),
    };
    let mut header: libc::msghdr = unsafe { std::mem::zeroed() };
    header.msg_iov = &mut iov;
    header.msg_iovlen = 1;
    header.msg_control = control.as_mut_ptr().cast();
    header.msg_controllen = std::mem::size_of_val(&control);
    let n = unsafe { libc::recvmsg(socket.as_raw_fd(), &mut header, libc::MSG_CMSG_CLOEXEC) };
    if n < 0 {
        return Err(io::Error::last_os_error());
    }
    let mut fds = Vec::new();
    unsafe {
        let mut cmsg = libc::CMSG_FIRSTHDR(&header);
        while !cmsg.is_null() {
            if (*cmsg).cmsg_level == libc::SOL_SOCKET && (*cmsg).cmsg_type == libc::SCM_RIGHTS {
                let count =
                    ((*cmsg).cmsg_len - libc::CMSG_LEN(0) as usize) / std::mem::size_of::<RawFd>();
                for index in 0..count {
                    fds.push(OwnedFd::from_raw_fd(std::ptr::read(
                        libc::CMSG_DATA(cmsg).cast::<RawFd>().add(index),
                    )));
                }
            }
            cmsg = libc::CMSG_NXTHDR(&header, cmsg);
        }
    }
    if header.msg_flags & (libc::MSG_TRUNC | libc::MSG_CTRUNC) != 0 || fds.len() > 1 {
        return Err(io::Error::other("invalid mount supervisor datagram"));
    }
    let value = serde_json::from_slice(&data[..n as usize]).map_err(io::Error::other)?;
    Ok((value, fds.pop()))
}
