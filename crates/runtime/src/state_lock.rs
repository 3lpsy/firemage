use std::sync::{Mutex, MutexGuard, PoisonError};

pub(crate) trait StateLock<T> {
    fn lock_checked(&self, name: &'static str) -> anyhow::Result<MutexGuard<'_, T>>;
    fn lock_for_cleanup(&self) -> MutexGuard<'_, T>;
    fn lock_or_reset_cache(&self) -> MutexGuard<'_, T>
    where
        T: Default;
}

impl<T> StateLock<T> for Mutex<T> {
    fn lock_checked(&self, name: &'static str) -> anyhow::Result<MutexGuard<'_, T>> {
        self.lock()
            .map_err(|_| anyhow::anyhow!("{name} state is poisoned; restart the daemon"))
    }

    // Cleanup still has to cancel registered operations. Leave the poison set to refuse admission.
    fn lock_for_cleanup(&self) -> MutexGuard<'_, T> {
        self.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn lock_or_reset_cache(&self) -> MutexGuard<'_, T>
    where
        T: Default,
    {
        match self.lock() {
            Ok(cache) => cache,
            Err(poisoned) => {
                let mut cache = poisoned.into_inner();
                *cache = T::default();
                self.clear_poison();
                cache
            }
        }
    }
}
