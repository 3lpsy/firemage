use crate::{
    SyncResult, WorkerStatus,
    control::{self, Command, Reply},
};
use firemage_mount_types::SyncOperation;
use std::{
    io,
    os::fd::RawFd,
    os::unix::net::UnixDatagram,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

/// Clones share only short control exchanges; waiting for data work never holds this mutex.
#[derive(Clone)]
pub struct WorkerClient {
    pub(crate) socket: Arc<Mutex<Transport>>,
}
pub(crate) struct Transport {
    pub socket: UnixDatagram,
    pub failed: bool,
    pub fence: Option<crate::WorkerCancellation>,
}
impl WorkerClient {
    pub fn is_failed(&self) -> bool {
        self.socket
            .lock()
            .map_or(true, |transport| transport.failed)
    }
    pub(crate) fn exchange(&self, command: Command, fd: Option<RawFd>) -> io::Result<Reply> {
        self.exchange_timeout(command, fd, Duration::from_secs(2))
    }
    pub(crate) fn exchange_timeout(
        &self,
        command: Command,
        fd: Option<RawFd>,
        timeout: Duration,
    ) -> io::Result<Reply> {
        let mut transport = self
            .socket
            .lock()
            .map_err(|_| io::Error::other("mount client lock failed"))?;
        if transport.failed {
            return Err(io::Error::other("mount control channel is poisoned"));
        }
        let result = (|| {
            transport
                .socket
                .set_read_timeout(Some(timeout.min(Duration::from_millis(100))))?;
            transport
                .socket
                .set_write_timeout(Some(timeout.min(Duration::from_secs(2))))?;
            control::send(&transport.socket, &command, fd)?;
            let deadline = Instant::now() + timeout.min(Duration::from_secs(2));
            let (reply, fd) = loop {
                match control::receive(&transport.socket) {
                    Ok(reply) => break reply,
                    Err(error)
                        if matches!(
                            error.kind(),
                            io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                        ) =>
                    {
                        if transport
                            .fence
                            .as_ref()
                            .is_some_and(|fence| fence.is_exited().unwrap_or(true))
                        {
                            return Err(io::Error::other("mount writer exited"));
                        }
                        if Instant::now() >= deadline {
                            return Err(error);
                        }
                    }
                    Err(error) => return Err(error),
                }
            };
            if fd.is_some() {
                return Err(io::Error::other("unauthorized mount client descriptor"));
            }
            Ok(reply)
        })();
        match result {
            Ok(Reply::Deferred(reason)) => {
                Err(io::Error::other(crate::AdmissionDeferred { reason }))
            }
            Ok(Reply::Error(message)) => Err(io::Error::other(message)),
            Ok(Reply::Failed(failure)) => Err(io::Error::other(failure)),
            Ok(reply) => Ok(reply),
            Err(error) => {
                transport.failed = true;
                Err(error)
            }
        }
    }
    pub fn start_sync(
        &self,
        id: &str,
        restore: bool,
        operation: SyncOperation,
        blocking: bool,
        timeout: Duration,
    ) -> io::Result<String> {
        match self.exchange(
            Command::StartSync {
                id: id.into(),
                restore,
                operation,
                blocking,
                timeout_ms: timeout.as_millis().try_into().map_err(io::Error::other)?,
            },
            None,
        )? {
            Reply::Admitted { key } => Ok(key),
            _ => Err(io::Error::other("invalid mount sync admission reply")),
        }
    }
    pub fn poll_sync(&self, operation_id: &str) -> io::Result<Option<SyncResult>> {
        match self.exchange(
            Command::PollSync {
                operation_id: operation_id.into(),
            },
            None,
        )? {
            Reply::Operation(result) => Ok(result),
            _ => Err(io::Error::other("invalid mount sync poll reply")),
        }
    }
    pub fn acknowledge_sync(&self, operation_id: &str) -> io::Result<()> {
        match self.exchange(
            Command::AcknowledgeSync {
                operation_id: operation_id.into(),
            },
            None,
        )? {
            Reply::Done => Ok(()),
            _ => Err(io::Error::other("invalid mount result retirement reply")),
        }
    }
    pub fn cancel_sync(&self, operation_id: &str) -> io::Result<()> {
        match self.exchange(
            Command::CancelSync {
                operation_id: operation_id.into(),
            },
            None,
        )? {
            Reply::Done => Ok(()),
            _ => Err(io::Error::other("invalid mount cancellation reply")),
        }
    }
    pub fn status(&self) -> io::Result<WorkerStatus> {
        match self.exchange(Command::Status, None)? {
            Reply::Status(status) => Ok(*status),
            _ => Err(io::Error::other("invalid mount status reply")),
        }
    }
    pub(crate) fn wait_command(&self, key: String, deadline: Instant) -> io::Result<Reply> {
        loop {
            match self.exchange(Command::PollResult { key: key.clone() }, None)? {
                Reply::Admitted { .. } => {}
                reply => return Ok(reply),
            }
            if Instant::now() >= deadline {
                let _ = self.cancel_sync(&key);
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "mount worker operation timed out",
                ));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    pub fn sync(&self, id: &str, timeout: Duration) -> io::Result<u64> {
        self.sync_mode(id, false, timeout)
    }
    pub fn sync_restore(&self, id: &str, timeout: Duration) -> io::Result<u64> {
        self.sync_mode(id, true, timeout)
    }
    fn sync_mode(&self, id: &str, restore: bool, timeout: Duration) -> io::Result<u64> {
        let deadline = Instant::now() + timeout;
        let reply = match self.exchange(
            Command::Sync {
                id: id.into(),
                restore,
            },
            None,
        )? {
            Reply::Admitted { key } => self.wait_command(key, deadline)?,
            reply => reply,
        };
        match reply {
            Reply::Revision(revision) => Ok(revision),
            _ => Err(io::Error::other("invalid mount sync result")),
        }
    }
}
