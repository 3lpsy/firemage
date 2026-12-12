use crate::control::{Command, Reply};
use firemage_mount_protocol::BarrierAction;
use firemage_mount_types::{Direction, MountDefinition, Revision};
use std::io;
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::net::{UnixDatagram, UnixStream};
use std::path::PathBuf;
use std::process::Child;

pub const DEFAULT_ADDRESS_SPACE_MIB: u64 = 2048;

pub struct WorkerConfig {
    pub address_space_mib: u64,
    pub pending_ignores: Vec<firemage_mount_types::MountFilter>,
    pub definition: MountDefinition,
    pub state_dir: PathBuf,
    pub local_root: Option<PathBuf>,
    pub local_identity: Option<(u64, u64)>,
}
pub struct WorkerHandle {
    pub(crate) socket: UnixDatagram,
    pub(crate) process: Child,
    pub(crate) relay: firemage_logging::StderrRelay,
    pub(crate) exit: Option<std::process::ExitStatus>,
    pub(crate) writer: Option<crate::WorkerCancellation>,
    pub(crate) source_lock: Option<std::fs::File>,
    pub(crate) launch_aliases: Option<tempfile::TempDir>,
    pub(crate) client_socket: Option<std::sync::Arc<std::sync::Mutex<crate::client::Transport>>>,
    pub(crate) operation_timeout: std::time::Duration,
}
impl WorkerHandle {
    pub fn client(&mut self) -> io::Result<crate::WorkerClient> {
        let socket = match &self.client_socket {
            Some(socket) => socket.clone(),
            None => self
                .client_socket
                .insert(std::sync::Arc::new(std::sync::Mutex::new(
                    crate::client::Transport {
                        socket: self.socket.try_clone()?,
                        failed: false,
                        fence: self.writer.clone(),
                    },
                )))
                .clone(),
        };
        Ok(crate::WorkerClient { socket })
    }
    pub fn is_alive(&mut self) -> io::Result<bool> {
        Ok(self.exit_status()?.is_none())
    }
    pub fn spawn(config: WorkerConfig) -> io::Result<Self> {
        crate::launch::spawn(
            config,
            crate::LaunchControl::new(
                std::time::Instant::now() + std::time::Duration::from_secs(90),
            ),
            firemage_mount_types::DEFAULT_AUDIT_INTERVAL,
        )
    }
    /// `audit` is how often the local source re-hashes every file; see `DEFAULT_AUDIT_INTERVAL`.
    pub fn spawn_cancellable(
        config: WorkerConfig,
        control: crate::LaunchControl,
        audit: std::time::Duration,
    ) -> io::Result<Self> {
        crate::launch::spawn(config, control, audit)
    }
    /// `identity` names a remote source tree; `rebind` accepts one the baselines do not describe.
    pub fn set_source(
        &mut self,
        stream: UnixStream,
        binding: String,
        epoch: u64,
        identity: Option<String>,
        rebind: bool,
    ) -> io::Result<()> {
        self.done(
            Command::Source {
                binding,
                epoch,
                identity,
                rebind,
            },
            Some(stream.as_raw_fd()),
        )
    }
    pub fn disconnect_source(&mut self, epoch: u64) -> io::Result<()> {
        self.done(Command::DisconnectSource { epoch }, None)
    }
    pub fn serve_endpoint(
        &mut self,
        stream: UnixStream,
        binding: String,
        epoch: u64,
    ) -> io::Result<()> {
        self.done(
            Command::ServeEndpoint { binding, epoch },
            Some(stream.as_raw_fd()),
        )
    }
    pub fn attach(
        &mut self,
        id: String,
        binding: String,
        epoch: u64,
        stream: UnixStream,
        direction: Direction,
    ) -> io::Result<()> {
        self.attach_generation(id, binding, epoch, stream, direction, 0)
    }
    pub fn attach_generation(
        &mut self,
        id: String,
        binding: String,
        epoch: u64,
        stream: UnixStream,
        direction: Direction,
        generation: u64,
    ) -> io::Result<()> {
        self.done(
            Command::Attach {
                id,
                generation,
                binding,
                epoch,
                direction,
            },
            Some(stream.as_raw_fd()),
        )
    }
    pub fn sync(&mut self, id: &str) -> io::Result<Revision> {
        self.synchronize(id, false)
    }
    pub fn sync_restore(&mut self, id: &str) -> io::Result<Revision> {
        self.synchronize(id, true)
    }
    fn synchronize(&mut self, id: &str, restore: bool) -> io::Result<Revision> {
        match self.command(
            Command::Sync {
                id: id.into(),
                restore,
            },
            None,
        )? {
            Reply::Revision(revision) => Ok(revision),
            _ => Err(io::Error::other("invalid mount sync reply")),
        }
    }
    pub fn freeze_sync(&mut self, id: &str) -> io::Result<Revision> {
        match self.command(Command::FreezeSync { id: id.into() }, None)? {
            Reply::Revision(revision) => Ok(revision),
            _ => Err(io::Error::other("invalid mount sync reply")),
        }
    }
    /// Drops one attachment's baseline, for example when its guest disk is replaced.
    pub fn forget(&mut self, id: &str) -> io::Result<()> {
        self.done(Command::Forget { id: id.into() }, None)
    }
    /// Drops baselines of attachments not in `ids`.
    pub fn retain(&mut self, ids: Vec<String>) -> io::Result<()> {
        self.done(Command::Retain { ids }, None)
    }
    pub fn barrier(&mut self, id: &str, action: BarrierAction) -> io::Result<bool> {
        match self.command(
            Command::Barrier {
                id: id.into(),
                action,
            },
            None,
        )? {
            Reply::Frozen(frozen) => Ok(frozen),
            _ => Err(io::Error::other("invalid barrier reply")),
        }
    }
    pub fn detach(&mut self, id: &str) -> io::Result<()> {
        self.done(Command::Detach { id: id.into() }, None)
    }
    pub fn status(&mut self) -> io::Result<crate::WorkerStatus> {
        match self.command(Command::Status, None)? {
            Reply::Status(status) => Ok(*status),
            _ => Err(io::Error::other("invalid worker status")),
        }
    }
    fn done(&mut self, command: Command, fd: Option<RawFd>) -> io::Result<()> {
        match self.command(command, fd)? {
            Reply::Done => Ok(()),
            _ => Err(io::Error::other("invalid worker acknowledgement")),
        }
    }
}
