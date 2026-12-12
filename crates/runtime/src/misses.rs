use crate::state_lock::StateLock;
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

/// What refresh passes remember about a live VMM that answered late; lost on restart by design.
#[derive(Clone, Default)]
pub(crate) struct VmmTolerance {
    pub(crate) probes: Misses,
    pub(crate) admissions: Misses,
    proven_quarantines: Arc<Mutex<HashSet<String>>>,
}

impl VmmTolerance {
    pub(crate) fn note_proven_quarantine(&self, id: &str) {
        self.proven_quarantines
            .lock_or_reset_cache()
            .insert(id.into());
    }

    /// Consumes the note, so each repair attempt follows a proof from the pass before it.
    pub(crate) fn take_proven_quarantine(&self, id: &str) -> bool {
        self.proven_quarantines.lock_or_reset_cache().remove(id)
    }

    pub(crate) fn forget(&self, id: &str) {
        self.probes.clear(id);
        self.admissions.clear(id);
        self.take_proven_quarantine(id);
    }
}

/// A run of consecutive failures of one check.
#[derive(Clone, Copy)]
pub(crate) struct Miss {
    pub(crate) count: u32,
    first: Instant,
    /// Extra age only tests add: a monotonic clock cannot be set before a young host's boot.
    aged: Duration,
}

impl Miss {
    pub(crate) fn elapsed(&self) -> Duration {
        self.first.elapsed() + self.aged
    }

    fn started() -> Self {
        Self {
            count: 0,
            first: Instant::now(),
            aged: Duration::ZERO,
        }
    }
}

/// Consecutive failures of one check per VM, so one slow answer is told from a lasting fault.
#[derive(Clone, Default)]
pub(crate) struct Misses(Arc<Mutex<HashMap<String, Miss>>>);

impl Misses {
    pub(crate) fn record(&self, id: &str) -> Miss {
        let mut misses = self.0.lock_or_reset_cache();
        let miss = misses.entry(id.into()).or_insert_with(Miss::started);
        miss.count = miss.count.saturating_add(1);
        *miss
    }

    /// Ends the run and returns whether there was one.
    pub(crate) fn clear(&self, id: &str) -> bool {
        self.0.lock_or_reset_cache().remove(id).is_some()
    }

    /// Ages the run as if it began `age` earlier, sparing tests the real wait.
    #[cfg(test)]
    pub(crate) fn backdate(&self, id: &str, age: Duration) {
        let mut misses = self.0.lock_or_reset_cache();
        misses.get_mut(id).expect("no recorded miss").aged += age;
    }

    /// Starts a run already past every bound, for tests about what follows the tolerance.
    #[cfg(test)]
    pub(crate) fn exhaust(&self, id: &str) {
        let mut misses = self.0.lock_or_reset_cache();
        let miss = misses.entry(id.into()).or_insert_with(Miss::started);
        (miss.count, miss.aged) = (1000, Duration::from_secs(3600));
    }
}

#[cfg(test)]
mod tests;
