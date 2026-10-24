use firemage_request_signing::ResolutionStamp;
use std::{
    collections::BTreeMap,
    sync::{Arc, Weak},
    time::Instant,
};
use tokio::sync::Mutex;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct DocumentKey {
    pub owner: String,
    pub refresh_generation: u64,
    pub provider: String,
    pub revision: i64,
    pub mount: String,
    pub path: String,
    pub engine: u8,
    pub version: Option<u64>,
}

#[derive(Clone)]
pub(crate) struct Document {
    pub fields: serde_json::Map<String, serde_json::Value>,
    pub stamp: ResolutionStamp,
}

#[derive(Default)]
pub(crate) struct RemoteCache {
    entries: Mutex<BTreeMap<DocumentKey, Document>>,
    locks: Mutex<BTreeMap<DocumentKey, Weak<Mutex<()>>>>,
}

impl RemoteCache {
    pub async fn refresh(&self, owner: &str) {
        self.entries
            .lock()
            .await
            .retain(|key, _| key.owner != owner);
    }

    pub async fn get(&self, key: &DocumentKey) -> Option<Document> {
        let mut entries = self.entries.lock().await;
        entries.retain(|_, document| {
            document
                .stamp
                .expires_at
                .is_some_and(|deadline| deadline > Instant::now())
        });
        entries.get(key).cloned()
    }

    pub async fn remove(&self, key: &DocumentKey) {
        self.entries.lock().await.remove(key);
    }

    pub async fn insert(&self, key: DocumentKey, document: Document) {
        if !document.stamp.is_cacheable
            || document
                .stamp
                .expires_at
                .is_none_or(|deadline| deadline <= Instant::now())
        {
            return;
        }
        let expected = document
            .stamp
            .dependencies
            .iter()
            .find(|dependency| dependency.kind == firemage_request_signing::DependencyKind::Refresh)
            .map(|dependency| dependency.revision);
        // Old responses can never populate the key used by a later durable refresh generation.
        if expected != Some(key.refresh_generation) {
            return;
        }
        let mut entries = self.entries.lock().await;
        if entries.len() >= 128
            && let Some(oldest) = entries.keys().next().cloned()
        {
            entries.remove(&oldest);
        }
        entries.insert(key, document);
    }

    /// A cancelled reader drops its owned mutex guard; the next waiter becomes the fetcher.
    pub async fn lock(&self, key: &DocumentKey) -> tokio::sync::OwnedMutexGuard<()> {
        let lock = {
            let mut locks = self.locks.lock().await;
            locks.retain(|_, lock| lock.strong_count() > 0);
            let lock = locks
                .get(key)
                .and_then(Weak::upgrade)
                .unwrap_or_else(|| Arc::new(Mutex::new(())));
            locks.insert(key.clone(), Arc::downgrade(&lock));
            lock
        };
        lock.lock_owned().await
    }
}
