use crate::{
    WorkerClient,
    control::{Command, Reply},
};
use firemage_mount_protocol::BarrierAction;
use firemage_mount_types::Direction;
use std::{
    io,
    os::fd::AsRawFd,
    os::unix::net::UnixStream,
    time::{Duration, Instant},
};
impl WorkerClient {
    /// Register bounded diagnostic identities without queueing filesystem work.
    pub fn watch_diagnostics(
        &self,
        id: &str,
        watch: firemage_mount_types::MountIssueWatch,
    ) -> io::Result<()> {
        watch.ensure_valid().map_err(io::Error::other)?;
        match self.exchange(
            Command::WatchDiagnostics {
                id: id.into(),
                watch,
            },
            None,
        )? {
            Reply::Done => Ok(()),
            _ => Err(io::Error::other("invalid diagnostic watch acknowledgement")),
        }
    }
    #[allow(clippy::too_many_arguments)]
    pub fn admit_attach_generation(
        &self,
        id: String,
        binding: String,
        epoch: u64,
        stream: UnixStream,
        direction: Direction,
        generation: u64,
        blocking: bool,
    ) -> io::Result<String> {
        self.admitted(
            Command::AdmitAttach {
                id,
                binding,
                epoch,
                direction,
                generation,
                blocking,
            },
            Some(stream.as_raw_fd()),
        )
    }
    pub fn admit_source(
        &self,
        stream: UnixStream,
        binding: String,
        epoch: u64,
        identity: Option<String>,
        rebind: bool,
    ) -> io::Result<String> {
        self.admitted(
            Command::Source {
                binding,
                epoch,
                identity,
                rebind,
            },
            Some(stream.as_raw_fd()),
        )
    }
    fn admitted(&self, command: Command, fd: Option<i32>) -> io::Result<String> {
        match self.exchange(command, fd)? {
            Reply::Admitted { key } => Ok(key),
            _ => Err(io::Error::other("invalid mount command admission reply")),
        }
    }
    /// A consumed actor completion retires its key; `None` still needs polling or a writer fence.
    pub fn poll_command(&self, key: &str) -> io::Result<Option<crate::CommandResult>> {
        match self.exchange(Command::PollAdmission { key: key.into() }, None)? {
            Reply::Command(result) => Ok(result),
            _ => Err(io::Error::other("invalid mount command completion reply")),
        }
    }
    /// This acknowledges cancellation admission. Poll completion or fence the writer afterward.
    pub fn cancel_command(&self, key: &str) -> io::Result<()> {
        self.cancel_sync(key)
    }
    fn completed(&self, command: Command, fd: Option<i32>, timeout: Duration) -> io::Result<Reply> {
        let deadline = Instant::now() + timeout;
        match self.exchange(command, fd)? {
            Reply::Admitted { key } => self.wait_command(key, deadline),
            reply => Ok(reply),
        }
    }
    fn done(&self, command: Command, fd: Option<i32>, timeout: Duration) -> io::Result<()> {
        match self.completed(command, fd, timeout)? {
            Reply::Done => Ok(()),
            _ => Err(io::Error::other("invalid mount completion reply")),
        }
    }
    pub fn attach_generation(
        &self,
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
                binding,
                epoch,
                direction,
                generation,
            },
            Some(stream.as_raw_fd()),
            Duration::from_secs(90),
        )
    }
    pub fn set_source(
        &self,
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
            Duration::from_secs(60),
        )
    }
    pub fn detach(&self, id: &str) -> io::Result<()> {
        self.done(
            Command::Detach { id: id.into() },
            None,
            Duration::from_secs(60),
        )
    }
    pub fn disconnect_source(&self, epoch: u64) -> io::Result<()> {
        self.done(
            Command::DisconnectSource { epoch },
            None,
            Duration::from_secs(60),
        )
    }
    pub fn barrier(&self, id: &str, action: BarrierAction) -> io::Result<bool> {
        match self.completed(
            Command::Barrier {
                id: id.into(),
                action,
            },
            None,
            Duration::from_secs(60),
        )? {
            Reply::Frozen(frozen) => Ok(frozen),
            _ => Err(io::Error::other("invalid mount barrier reply")),
        }
    }
    pub fn freeze_sync(&self, id: &str) -> io::Result<u64> {
        match self.completed(
            Command::FreezeSync { id: id.into() },
            None,
            Duration::from_secs(60),
        )? {
            Reply::Revision(revision) => Ok(revision),
            _ => Err(io::Error::other("invalid frozen mount sync reply")),
        }
    }
    pub fn admit_renew_generation(
        &self,
        id: &str,
        previous: u64,
        generation: u64,
    ) -> io::Result<String> {
        self.admitted(
            Command::RenewGeneration {
                id: id.into(),
                previous,
                generation,
            },
            None,
        )
    }
    pub fn admit_forget(&self, id: &str) -> io::Result<String> {
        self.admitted(Command::Forget { id: id.into() }, None)
    }
    pub fn forget(&self, id: &str) -> io::Result<()> {
        self.done(
            Command::Forget { id: id.into() },
            None,
            Duration::from_secs(60),
        )
    }
    pub fn retain(&self, ids: Vec<String>) -> io::Result<()> {
        self.done(Command::Retain { ids }, None, Duration::from_secs(60))
    }
}
