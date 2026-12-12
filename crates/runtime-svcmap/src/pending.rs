#![allow(unsafe_code)]
use std::os::fd::{AsRawFd, OwnedFd};

// Keep the source port reserved until its firewall grant is removed, including cancellation.
pub(super) struct PendingGrant {
    vm: String,
    connection: String,
    socket: Option<OwnedFd>,
    quarantine: std::time::Duration,
    permits: Vec<tokio::sync::OwnedSemaphorePermit>,
}
impl PendingGrant {
    pub fn new(vm: String, connection: String, socket: OwnedFd) -> Self {
        Self {
            vm,
            connection,
            socket: Some(socket),
            quarantine: std::time::Duration::ZERO,
            permits: Vec::new(),
        }
    }
    pub fn with_permits(mut self, permits: Vec<tokio::sync::OwnedSemaphorePermit>) -> Self {
        self.permits = permits;
        self
    }
    pub fn with_quarantine(mut self, duration: std::time::Duration) -> Self {
        self.quarantine = duration;
        self
    }
    pub fn take(mut self) -> std::io::Result<(OwnedFd, Vec<tokio::sync::OwnedSemaphorePermit>)> {
        Ok((
            self.socket
                .take()
                .ok_or_else(|| std::io::Error::other("missing pending socket"))?,
            std::mem::take(&mut self.permits),
        ))
    }
}
impl Drop for PendingGrant {
    fn drop(&mut self) {
        let Some(socket) = self.socket.take() else {
            return;
        };
        unsafe {
            libc::shutdown(socket.as_raw_fd(), libc::SHUT_RDWR);
        }
        let permits = std::mem::take(&mut self.permits);
        let quarantine = self.quarantine;
        let vm = self.vm.clone();
        let connection = self.connection.clone();
        tokio::spawn(async move {
            revoke(&vm, &connection).await;
            tokio::time::sleep(quarantine).await;
            drop((socket, permits));
        });
    }
}

// Failed removal cannot make the reserved tuple reusable until the nft lease expires.
pub(super) async fn revoke(vm: &str, connection: &str) {
    if firemage_network::revoke_service_connection(vm, connection)
        .await
        .is_err()
    {
        tokio::time::sleep(std::time::Duration::from_secs(31)).await;
    }
}

#[cfg(test)]
mod tests;
