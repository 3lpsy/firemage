use std::io::{self, Read, Write};
use std::sync::Arc;
use std::time::{Duration, Instant};
pub(crate) type Timeout<T> = fn(&T, Option<Duration>) -> io::Result<()>;
pub(crate) struct DeadlineIo<T> {
    pub inner: T,
    pub setter: Option<Timeout<T>>,
    pub timeout: Option<Option<Duration>>,
    pub deadline: Option<Instant>,
    pub context: Option<firemage_mount_sync::OperationContext>,
    pub failed: bool,
    pub interrupted: Option<Arc<io::Error>>,
}
impl<T> DeadlineIo<T> {
    // Only the transport adapter records reconnect provenance; local payload errors stay terminal.
    pub(crate) fn fail(&mut self, error: io::Error) -> io::Error {
        self.failed = true;
        if self.interrupted.is_some() {
            return self.poisoned();
        }
        if matches!(
            error.kind(),
            io::ErrorKind::NotConnected
                | io::ErrorKind::UnexpectedEof
                | io::ErrorKind::BrokenPipe
                | io::ErrorKind::ConnectionReset
                | io::ErrorKind::ConnectionAborted
                | io::ErrorKind::TimedOut
                | io::ErrorKind::WriteZero
        ) || firemage_mount_sync::work_interruption_kind(&error).is_some()
        {
            let error = Arc::new(error);
            self.interrupted = Some(error.clone());
            return interrupted(error);
        }
        error
    }
    pub(crate) fn poisoned(&self) -> io::Error {
        self.interrupted
            .clone()
            .map_or_else(|| io::Error::other("mount stream is poisoned"), interrupted)
    }
    pub(crate) fn ensure_budget(&mut self) -> io::Result<()> {
        if self.failed {
            return Err(self.poisoned());
        }
        if let Some(context) = &self.context {
            context.checkpoint()?;
        }
        let deadline = self
            .context
            .as_ref()
            .map(|context| context.deadline())
            .transpose()?
            .map(|deadline| {
                self.deadline
                    .map_or(deadline, |header| header.min(deadline))
            })
            .or(self.deadline);
        if let Some(deadline) = deadline {
            let remaining = deadline
                .checked_duration_since(Instant::now())
                .filter(|v| !v.is_zero())
                .ok_or_else(|| {
                    io::Error::new(io::ErrorKind::TimedOut, "mount operation deadline exceeded")
                })?;
            self.set_timeout(Some(remaining.min(Duration::from_millis(100))))?;
        } else {
            self.set_timeout(None)?;
        }
        Ok(())
    }
    fn set_timeout(&mut self, timeout: Option<Duration>) -> io::Result<()> {
        if self.timeout != Some(timeout)
            && let Some(setter) = self.setter
        {
            setter(&self.inner, timeout)?;
            self.timeout = Some(timeout);
        }
        Ok(())
    }
}
impl<T: Read> Read for DeadlineIo<T> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        loop {
            if let Err(error) = self.ensure_budget() {
                return Err(self.fail(error));
            }
            match self.inner.read(buffer) {
                Err(error)
                    if self.setter.is_some()
                        && (self.deadline.is_some() || self.context.is_some())
                        && matches!(
                            error.kind(),
                            io::ErrorKind::WouldBlock
                                | io::ErrorKind::TimedOut
                                | io::ErrorKind::Interrupted
                        ) =>
                {
                    continue;
                }
                Err(error) => {
                    return Err(self.fail(error));
                }
                Ok(0) if !buffer.is_empty() => {
                    let _ = self.fail(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "mount peer disconnected",
                    ));
                    return Ok(0);
                }
                result => return result,
            }
        }
    }
}
impl<T: Write> Write for DeadlineIo<T> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        loop {
            if let Err(error) = self.ensure_budget() {
                return Err(self.fail(error));
            }
            match self.inner.write(buffer) {
                Err(error)
                    if self.setter.is_some()
                        && matches!(
                            error.kind(),
                            io::ErrorKind::WouldBlock
                                | io::ErrorKind::TimedOut
                                | io::ErrorKind::Interrupted
                        ) =>
                {
                    continue;
                }
                Err(error) => {
                    return Err(self.fail(error));
                }
                Ok(0) if !buffer.is_empty() => {
                    return Err(self.fail(io::Error::new(
                        io::ErrorKind::WriteZero,
                        "mount peer stopped accepting writes",
                    )));
                }
                result => return result,
            }
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        if let Err(error) = self.ensure_budget() {
            return Err(self.fail(error));
        }
        if let Err(error) = self.inner.flush() {
            return Err(self.fail(error));
        }
        if let Err(error) = self.ensure_budget() {
            return Err(self.fail(error));
        }
        Ok(())
    }
}

#[derive(Debug)]
struct Interrupted(Arc<io::Error>);
impl std::fmt::Display for Interrupted {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(self.0.as_ref(), formatter)
    }
}
impl std::error::Error for Interrupted {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(self.0.as_ref())
    }
}
fn interrupted(error: Arc<io::Error>) -> io::Error {
    io::Error::new(io::ErrorKind::NotConnected, Interrupted(error))
}

#[cfg(test)]
#[path = "tests/deadline_tests.rs"]
mod tests;

#[cfg(unix)]
pub fn socket_timeout<T: std::os::fd::AsRawFd>(
    socket: &T,
    timeout: Option<Duration>,
) -> io::Result<()> {
    let timeout = timeout.unwrap_or_default();
    let value = libc::timeval {
        tv_sec: timeout.as_secs().try_into().map_err(io::Error::other)?,
        tv_usec: timeout.subsec_micros().into(),
    };
    for option in [libc::SO_RCVTIMEO, libc::SO_SNDTIMEO] {
        if unsafe {
            libc::setsockopt(
                socket.as_raw_fd(),
                libc::SOL_SOCKET,
                option,
                (&value as *const libc::timeval).cast(),
                std::mem::size_of_val(&value) as _,
            )
        } != 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}
