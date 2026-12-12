use crate::datagrams::{PacketGuard, PendingPackets};
use crate::{
    DatagramDirection,
    control::{Channel, ParentMessage},
};
use std::{
    io,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

/// The parent's side of a running service worker; dropping it stops the supervisor.
pub struct WorkerHandle {
    pub(crate) channel: Arc<Channel>,
    pub(crate) cancel: CancellationToken,
    pub(crate) task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    pub(crate) expiry: Option<i64>,
    pub(crate) packets: Arc<Mutex<PendingPackets>>,
    pub(crate) next: AtomicU64,
    pub(crate) datagram_limit: usize,
}
impl WorkerHandle {
    pub fn certificate_expiry(&self) -> Option<i64> {
        self.expiry
    }
    pub fn is_running(&self) -> bool {
        !self.cancel.is_cancelled()
    }
    pub async fn shutdown(&self) {
        self.cancel.cancel();
        let task = self
            .task
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(task) = task {
            let _ = task.await;
        }
    }
    pub async fn datagram(
        &self,
        association: u64,
        direction: DatagramDirection,
        bytes: Vec<u8>,
    ) -> io::Result<Vec<u8>> {
        if bytes.len() > self.datagram_limit {
            return Err(io::Error::other("service datagram too large"));
        }
        let packet = self.next.fetch_add(1, Ordering::Relaxed);
        let (send, receive) = oneshot::channel();
        {
            let mut pending = self.packets.lock().map_err(|_| {
                self.cancel.cancel();
                io::Error::other("service datagram queue unavailable")
            })?;
            if pending.pending.len() >= 128 {
                return Err(io::Error::other("service datagram queue full"));
            }
            pending
                .pending
                .insert(packet, (association, direction, send));
        }
        let _pending = PacketGuard {
            packet,
            packets: self.packets.clone(),
        };
        let result = async {
            self.channel
                .send(
                    &ParentMessage::Datagram {
                        packet_id: packet,
                        association,
                        direction,
                        bytes,
                    },
                    None,
                )
                .await?;
            receive
                .await
                .map_err(|_| io::Error::other("service worker closed"))?
        };
        let result = tokio::time::timeout(Duration::from_secs(2), result).await;
        result.map_err(|_| io::Error::other("service datagram timeout"))?
    }
}
impl Drop for WorkerHandle {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}
