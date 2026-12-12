use crate::connection::ConnectionGuard;
use crate::{channel::Channel, message::Parent};
use anyhow::{Result, ensure};
use firemage_hardware_broker::HardwareFence;
use std::{
    collections::BTreeMap,
    os::fd::AsRawFd,
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, oneshot};
use tokio_util::sync::CancellationToken;

pub(crate) static STREAMS: LazyLock<Arc<Semaphore>> =
    LazyLock::new(|| Arc::new(Semaphore::new(firemage_hardware_types::MAX_STREAMS)));
pub(crate) struct Connection {
    pub cancel: CancellationToken,
    pub finished: oneshot::Sender<(u64, u64)>,
    pub _permit: OwnedSemaphorePermit,
}
pub(crate) type Connections = Arc<Mutex<BTreeMap<u64, Connection>>>;
/// The parent's side of a hardware worker; dropping it revokes the fence and stops it.
pub struct WorkerHandle {
    pub(crate) channel: Arc<Channel>,
    pub(crate) cancel: CancellationToken,
    pub(crate) fence: HardwareFence,
    pub(crate) connections: Connections,
    pub(crate) next: AtomicU64,
    pub(crate) task: Mutex<Option<tokio::task::JoinHandle<()>>>,
}
impl WorkerHandle {
    pub fn is_running(&self) -> bool {
        !self.cancel.is_cancelled()
    }
    pub async fn serve(
        &self,
        stream: std::net::TcpStream,
        cancel: CancellationToken,
    ) -> Result<(u64, u64)> {
        self.serve_descriptor(stream.into(), crate::message::SocketDomain::Tcp, cancel)
            .await
    }
    pub async fn serve_unix(
        &self,
        stream: std::os::unix::net::UnixStream,
        cancel: CancellationToken,
    ) -> Result<(u64, u64)> {
        self.serve_descriptor(stream.into(), crate::message::SocketDomain::Unix, cancel)
            .await
    }
    async fn serve_descriptor(
        &self,
        stream: std::os::fd::OwnedFd,
        domain: crate::message::SocketDomain,
        cancel: CancellationToken,
    ) -> Result<(u64, u64)> {
        self.fence.ensure_open()?;
        let permit = STREAMS
            .clone()
            .try_acquire_owned()
            .map_err(|_| anyhow::anyhow!("host hardware stream limit reached"))?;
        let connection = self
            .next
            .fetch_add(1, Ordering::Relaxed)
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("hardware connection identifiers exhausted"))?;
        let cancel = cancel.child_token();
        let (send, mut receive) = oneshot::channel();
        {
            let mut connections = self
                .connections
                .lock()
                .map_err(|_| anyhow::anyhow!("worker connections unavailable"))?;
            ensure!(
                connections.len() < 64 && self.is_running(),
                "VM hardware stream limit reached"
            );
            connections.insert(
                connection,
                Connection {
                    cancel: cancel.clone(),
                    finished: send,
                    _permit: permit,
                },
            );
        }
        let cleanup = ConnectionGuard {
            connections: self.connections.clone(),
            connection,
            channel: self.channel.clone(),
            fence: self.fence.clone(),
        };
        self.channel
            .send(
                &Parent::Open { connection, domain },
                Some(stream.as_raw_fd()),
            )
            .await?;
        drop(stream);
        let result = tokio::select! {
            result = &mut receive => Ok(result?),
            _ = cancel.cancelled() => {
                let _ = self.channel.send(&Parent::Close { connection }, None).await;
                match tokio::time::timeout(Duration::from_secs(12), &mut receive).await {
                    Ok(result) => Ok(result?),
                    Err(_) => { self.shutdown().await; anyhow::bail!("hardware worker failed to close a connection"); }
                }
            }
            _ = self.cancel.cancelled() => anyhow::bail!("hardware worker stopped"),
        };
        drop(cleanup);
        result
    }
    pub async fn shutdown(&self) {
        self.fence.revoke();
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
}
impl Drop for WorkerHandle {
    fn drop(&mut self) {
        self.fence.revoke();
        self.cancel.cancel();
    }
}
