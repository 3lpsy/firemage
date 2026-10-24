use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

pub(super) const TTL: Duration = Duration::from_secs(300);
// Above what the global login budget can add in one TTL, so a flood is throttled before it fills.
pub(super) const CAPACITY: usize = 2048;

pub(super) struct Pending {
    pub nonce: String,
    pub verifier: String,
    pub created: Instant,
}
#[derive(Clone, Default)]
pub(crate) struct BrowserState(Arc<Mutex<HashMap<String, Pending>>>);
impl BrowserState {
    /// Records a pending login; a full table refuses the new start instead of evicting others.
    pub(super) fn insert(&self, state: &str, nonce: String, verifier: String) -> bool {
        let mut pending = self.0.lock().unwrap_or_else(|error| error.into_inner());
        pending.retain(|_, value| value.created.elapsed() < TTL);
        if pending.len() >= CAPACITY {
            return false;
        }
        pending.insert(
            firemage_auth::token_hash(state),
            Pending {
                nonce,
                verifier,
                created: Instant::now(),
            },
        );
        true
    }
    pub(super) fn take(&self, state: &str) -> Option<Pending> {
        self.0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(&firemage_auth::token_hash(state))
            .filter(|value| value.created.elapsed() < TTL)
    }
}
