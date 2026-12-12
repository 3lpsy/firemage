use std::{collections::HashMap, sync::Arc};
use tokio::sync::{Mutex, OwnedMutexGuard};

/// The runtime's per-VM and named operation locks, one table for every crate that takes them.
#[derive(Clone, Default)]
pub struct Locks(pub(crate) Arc<Mutex<HashMap<String, Arc<Mutex<()>>>>>);
impl Locks {
    pub async fn lock(&self, id: &str) -> OwnedMutexGuard<()> {
        self.handle(id).await.lock_owned().await
    }
    /// Like `lock`, but `None` while another operation holds `id`.
    pub async fn try_lock(&self, id: &str) -> Option<OwnedMutexGuard<()>> {
        self.handle(id).await.try_lock_owned().ok()
    }
    async fn handle(&self, id: &str) -> Arc<Mutex<()>> {
        let mut locks = self.0.lock().await;
        // Reclaim idle IDs before growing the table. Guards and queued acquisitions keep an Arc.
        // At capacity, repeated cleanup costs stay amortized even when every lock is active.
        if !locks.contains_key(id) && locks.len() >= 1024 && locks.len() == locks.capacity() {
            locks.retain(|_, lock| Arc::strong_count(lock) > 1);
        }
        locks.entry(id.into()).or_default().clone()
    }
}
