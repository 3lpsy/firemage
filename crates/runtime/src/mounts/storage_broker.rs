use crate::Runtime;
use std::{
    collections::HashMap,
    net::Shutdown,
    os::unix::net::UnixStream,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::JoinHandle,
};

pub(crate) type StorageBrokers = Arc<tokio::sync::Mutex<HashMap<String, StorageBroker>>>;

pub(crate) struct StorageBroker {
    pub cancelled: Arc<AtomicBool>,
    pub socket: UnixStream,
    pub thread: JoinHandle<()>,
}
impl StorageBroker {
    // Closing both directions prevents another frame; joining drains any admitted HTTP operation.
    pub(crate) fn stop(self) -> anyhow::Result<()> {
        self.cancelled.store(true, Ordering::Release);
        let shutdown = self.socket.shutdown(Shutdown::Both);
        self.thread
            .join()
            .map_err(|_| anyhow::anyhow!("mount storage broker panicked"))?;
        match shutdown {
            Err(error) if error.kind() != std::io::ErrorKind::NotConnected => Err(error.into()),
            _ => Ok(()),
        }
    }
}
impl Runtime {
    pub(crate) async fn stop_mount_storage_broker(&self, id: &str) -> anyhow::Result<()> {
        let broker = self.mount_storage_brokers.lock().await.remove(id);
        if let Some(broker) = broker {
            crate::spawn_blocking_operation(move || broker.stop()).await??;
        }
        Ok(())
    }

    pub(crate) async fn shutdown_mount_storage_brokers(&self) -> anyhow::Result<()> {
        let brokers = std::mem::take(&mut *self.mount_storage_brokers.lock().await);
        let mut failure = None;
        for broker in brokers.into_values() {
            let result = crate::spawn_blocking_operation(move || broker.stop())
                .await
                .map_err(anyhow::Error::from)
                .and_then(|result| result);
            if let Err(error) = result {
                failure.get_or_insert(error);
            }
        }
        failure.map_or(Ok(()), Err)
    }
}
