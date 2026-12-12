use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const FIRST: Duration = Duration::from_secs(5);
const LONGEST: Duration = Duration::from_secs(300);
/// The cause is shown to the VM owner; long chains are cut.
const CAUSE_MAX: usize = 512;

/// When the next attempt is due, how many failed, and why the last one did.
type Entry = (Instant, u32, String);

/// Failed mount reattachments back off per VM instead of retrying on every refresh.
#[derive(Clone, Default)]
pub(crate) struct Retries(Arc<Mutex<HashMap<String, Entry>>>);

impl Retries {
    fn entries(&self) -> std::sync::MutexGuard<'_, HashMap<String, Entry>> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
    /// Refuses with the last failure's cause until the backoff expires.
    pub fn ensure_due(&self, vm: &str) -> anyhow::Result<()> {
        if let Some((next, _, cause)) = self.entries().get(vm) {
            let wait = next.saturating_duration_since(Instant::now());
            if !wait.is_zero() {
                return Err(firemage_errors::unavailable!(
                    "mount synchronization failed: {cause}; next retry in {}s",
                    wait.as_secs().max(1)
                ));
            }
        }
        Ok(())
    }
    /// Records a failure and returns the delay before the next attempt.
    pub fn record_failure(&self, vm: &str, cause: &anyhow::Error) -> Duration {
        let mut entries = self.entries();
        let failures = entries.get(vm).map_or(0, |(_, failures, _)| *failures) + 1;
        let delay = FIRST
            .saturating_mul(1 << (failures - 1).min(10))
            .min(LONGEST);
        let cause = firemage_redact::scrub(&format!("{cause:#}"))
            .chars()
            .take(CAUSE_MAX)
            .collect();
        entries.insert(vm.into(), (Instant::now() + delay, failures, cause));
        delay
    }
    pub fn clear(&self, vm: &str) {
        self.entries().remove(vm);
    }
}
