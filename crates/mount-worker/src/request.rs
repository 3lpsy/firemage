use crate::{
    WorkerHandle,
    control::{self, Command, Reply},
};
use std::{io, os::fd::RawFd};
impl WorkerHandle {
    pub(crate) fn command(&mut self, command: Command, fd: Option<RawFd>) -> io::Result<Reply> {
        self.command_with_timeout(command, fd, self.operation_timeout)
    }
    pub(crate) fn command_with_timeout(
        &mut self,
        command: Command,
        fd: Option<RawFd>,
        timeout: std::time::Duration,
    ) -> io::Result<Reply> {
        self.request(command, fd, std::time::Instant::now() + timeout, None)
    }
    pub(crate) fn request(
        &mut self,
        command: Command,
        fd: Option<RawFd>,
        deadline: std::time::Instant,
        control: Option<&crate::LaunchControl>,
    ) -> io::Result<Reply> {
        if let Some(control) = control {
            control.ensure_active()?;
        }
        if self.writer.is_some() {
            let client = self.client()?;
            let timeout = deadline.saturating_duration_since(std::time::Instant::now());
            let reply = match client.exchange_timeout(command, fd, timeout) {
                Ok(reply) => reply,
                Err(error) => {
                    if client.is_failed() {
                        let _ = self.shutdown();
                    }
                    return Err(error);
                }
            };
            return match reply {
                Reply::Admitted { key } => client.wait_command(key, deadline),
                reply => Ok(reply),
            };
        }
        if let Some(status) = self.exit_status()? {
            let status = firemage_logging::describe_exit(&status);
            return Err(io::Error::other(format!(
                "mount worker is not running ({status})"
            )));
        }
        let initializing = matches!(&command, Command::Initialize { .. }) && self.writer.is_none();
        control::send(&self.socket, &command, fd)?;
        let (reply, fd) = loop {
            if let Some(control) = control {
                control.ensure_active()?;
            }
            match control::receive(&self.socket) {
                Ok(reply) => break reply,
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) =>
                {
                    if !self.is_alive()? {
                        return Err(self.exited());
                    }
                    if std::time::Instant::now() >= deadline {
                        let _ = self.shutdown();
                        return Err(io::Error::new(
                            io::ErrorKind::TimedOut,
                            "mount worker request timed out",
                        ));
                    }
                }
                Err(error) => {
                    let _ = self.shutdown();
                    return Err(error);
                }
            }
        };
        if initializing && matches!(&reply, Reply::Done) {
            self.writer = Some(crate::WorkerCancellation::from_pidfd(fd.ok_or_else(
                || io::Error::other("worker did not supply its process identity"),
            )?)?);
        } else if fd.is_some() {
            let _ = self.shutdown();
            return Err(io::Error::other("worker returned unauthorized descriptor"));
        }
        match reply {
            Reply::Admitted { key } => self.client()?.wait_command(key, deadline),
            Reply::Error(message) => Err(io::Error::other(message)),
            Reply::Failed(failure) => Err(io::Error::other(failure)),
            reply => Ok(reply),
        }
    }
}
