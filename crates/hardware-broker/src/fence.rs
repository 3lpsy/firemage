#![allow(unsafe_code)]
use std::{
    os::fd::{AsRawFd, OwnedFd},
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
    },
};
use tokio_util::sync::CancellationToken;

/// Host-owned fence and shutdown descriptors survive compromised or unresponsive parser workers.
#[derive(Clone, Default)]
pub struct HardwareFence(Arc<Inner>);
#[derive(Default)]
struct Inner {
    closed: AtomicBool,
    cancel: CancellationToken,
    streams: Mutex<Vec<Weak<OwnedFd>>>,
}
impl HardwareFence {
    pub fn ensure_open(&self) -> anyhow::Result<()> {
        if self.0.streams.is_poisoned() && !self.0.closed.load(Ordering::Acquire) {
            self.revoke();
        }
        anyhow::ensure!(
            !self.0.closed.load(Ordering::Acquire),
            "hardware authority revoked"
        );
        Ok(())
    }
    pub fn cancellation(&self) -> CancellationToken {
        self.0.cancel.clone()
    }
    pub fn retain(&self, socket: OwnedFd) -> anyhow::Result<Arc<OwnedFd>> {
        let mut streams = match self.0.streams.lock() {
            Ok(streams) => streams,
            Err(error) => {
                drop(error);
                self.revoke();
                anyhow::bail!("hardware shutdown registry unavailable");
            }
        };
        self.ensure_open()?;
        streams.retain(|fd| fd.strong_count() > 0);
        anyhow::ensure!(
            streams.len() < firemage_hardware_types::MAX_VM_STREAMS,
            "hardware connection limit reached"
        );
        let socket = Arc::new(socket);
        streams.push(Arc::downgrade(&socket));
        Ok(socket)
    }
    pub fn revoke(&self) {
        self.0.closed.store(true, Ordering::Release);
        self.0.cancel.cancel();
        // Closing retained sockets is safe after the authority has been fenced.
        let mut streams = self
            .0
            .streams
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for socket in streams.drain(..).filter_map(|fd| fd.upgrade()) {
            unsafe {
                libc::shutdown(socket.as_raw_fd(), libc::SHUT_RDWR);
            }
        }
    }
}

#[cfg(test)]
mod tests;
