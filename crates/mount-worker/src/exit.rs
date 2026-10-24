use crate::WorkerHandle;
use std::{fmt, io, process::ExitStatus};

/// The mount worker is no longer running; Display carries its exit status.
#[derive(Debug)]
pub struct WorkerExited(pub ExitStatus);

impl fmt::Display for WorkerExited {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "mount worker exited ({})",
            firemage_logging::describe_exit(&self.0)
        )
    }
}

impl std::error::Error for WorkerExited {}

impl WorkerHandle {
    /// The exit status once the worker has exited. The first observation of an exit the host
    /// did not ask for logs it with the worker's last stderr lines.
    pub(crate) fn exit_status(&mut self) -> io::Result<Option<ExitStatus>> {
        if self.exit.is_none()
            && let Some(status) = self.process.try_wait()?
        {
            self.note_exit(status, false);
        }
        Ok(self.exit)
    }

    /// Records the exit once; `is_requested` marks a shutdown the host asked for.
    pub(crate) fn note_exit(&mut self, status: ExitStatus, is_requested: bool) {
        if self.exit.is_none() {
            self.exit = Some(status);
            self.relay.report_exit_blocking(Some(status), is_requested);
        }
    }

    /// `WorkerExited` for a worker known to have exited.
    pub(crate) fn exited(&self) -> io::Error {
        match self.exit {
            Some(status) => io::Error::other(WorkerExited(status)),
            None => io::Error::other("mount worker exited"),
        }
    }
}
