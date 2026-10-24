use crate::service::Service;
use std::{io, os::unix::net::UnixDatagram};

impl Service {
    /// Keeps the last tick error for status replies and logs each new one once, so a
    /// repeating failure does not flood the parent's log.
    pub(crate) fn set_error(&mut self, error: Option<String>) {
        match (&error, &self.error) {
            (Some(new), Some(old)) if new == old => {}
            (Some(new), _) => {
                tracing::debug!(error = %new, "mount worker pass ended with an issue")
            }
            (None, Some(_)) => {}
            (None, None) => {}
        }
        self.error = error;
    }
}

pub(crate) fn run(socket: UnixDatagram, service: Service) -> io::Result<()> {
    crate::pump::run(socket, service)
}
