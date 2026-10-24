use std::{
    collections::HashMap,
    hash::Hash,
    sync::{Mutex, PoisonError},
};

/// Keys remembered before the map resets; a reset only repeats one warning per key.
const MAX_KEYS: usize = 4096;

/// Log-on-change for retry loops: warn when a key's error text changes, note once when it
/// recovers, and stay silent while the same error repeats.
pub struct Dedup<K> {
    last: Mutex<HashMap<K, String>>,
}

impl<K> Default for Dedup<K> {
    fn default() -> Self {
        Self {
            last: Mutex::new(HashMap::new()),
        }
    }
}

impl<K: Eq + Hash + Clone> Dedup<K> {
    /// Whether `text` differs from the last error recorded for `key`; records it.
    pub fn is_new(&self, key: &K, text: &str) -> bool {
        let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        if last.get(key).is_some_and(|previous| previous == text) {
            return false;
        }
        if last.len() >= MAX_KEYS && !last.contains_key(key) {
            last.clear();
        }
        last.insert(key.clone(), text.to_owned());
        true
    }

    /// Whether `key` had an error recorded; clears it, so recovery is reported once.
    pub fn is_cleared(&self, key: &K) -> bool {
        self.last
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(key)
            .is_some()
    }
}

#[cfg(test)]
#[path = "tests/dedup_tests.rs"]
mod tests;
