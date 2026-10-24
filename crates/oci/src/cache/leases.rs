use super::Cache;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError, Weak},
};

/// In-flight pulls per digest. Prune checks this map, under its lock, before each removal.
#[derive(Default)]
pub(super) struct Leases(Mutex<HashMap<String, usize>>);

impl Leases {
    pub(super) fn lock(&self) -> MutexGuard<'_, HashMap<String, usize>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Keeps one digest's blob and markers from being pruned until dropped.
pub(crate) struct Lease {
    cache: Cache,
    digest: String,
}

impl Lease {
    pub(super) fn new(cache: &Cache, digest: &str) -> Self {
        *cache.0.leases.lock().entry(digest.to_owned()).or_default() += 1;
        Self {
            cache: cache.clone(),
            digest: digest.to_owned(),
        }
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let mut leases = self.cache.0.leases.lock();
        if let Some(count) = leases.get_mut(&self.digest) {
            *count -= 1;
            if *count == 0 {
                leases.remove(&self.digest);
            }
        }
    }
}

type Key = (String, String);

/// Single flight per (source, digest); an entry goes away once nothing holds or awaits it.
#[derive(Default)]
pub(super) struct Locks(Mutex<HashMap<Key, Weak<tokio::sync::Mutex<()>>>>);

impl Locks {
    pub(super) async fn acquire(
        &self,
        source: &str,
        digest: &str,
    ) -> tokio::sync::OwnedMutexGuard<()> {
        let mutex = {
            let mut locks = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            locks.retain(|_, lock| lock.strong_count() > 0);
            let key = (source.to_owned(), digest.to_owned());
            match locks.get(&key).and_then(Weak::upgrade) {
                Some(mutex) => mutex,
                None => {
                    let mutex = Arc::default();
                    locks.insert(key, Arc::downgrade(&mutex));
                    mutex
                }
            }
        };
        mutex.lock_owned().await
    }
}
