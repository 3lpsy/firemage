//! Explicitly enabled, process-local timing for the instrumented benchmark executable only.
mod record;
mod snapshot;

pub(crate) use record::{Phase, Recorder, Selection};
pub use snapshot::{Admissions, FileFlushes, PhaseTimes, Snapshot};
use std::{
    io,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

static STORE: OnceLock<Arc<Store>> = OnceLock::new();

#[derive(Default)]
struct Store {
    totals: Mutex<Snapshot>,
    invalid: AtomicBool,
}

/// Counters are cumulative for the lifetime of this process; installation never resets them.
pub fn enable() -> io::Result<()> {
    STORE
        .set(Arc::new(Store::default()))
        .map_err(|_| io::Error::other("benchmark batch timing already enabled"))
}

/// Finished batches only; a validated terminal report is required to establish completeness.
pub fn snapshot() -> io::Result<Option<Snapshot>> {
    STORE.get().map(|store| store.snapshot()).transpose()
}

impl Store {
    fn snapshot(&self) -> io::Result<Snapshot> {
        let totals = self
            .totals
            .lock()
            .map_err(|_| io::Error::other("benchmark batch timing accumulator poisoned"))?;
        if self.invalid.load(Ordering::Relaxed) {
            return Err(io::Error::other("benchmark batch timing unavailable"));
        }
        Ok(totals.clone())
    }
}

#[cfg(test)]
pub(crate) fn isolated(size: usize) -> (Recorder, impl Fn() -> io::Result<Snapshot>) {
    let store = Arc::new(Store::default());
    let recorder = Recorder::with_store(Some(store.clone()), size).unwrap();
    (recorder, move || store.snapshot())
}

#[cfg(test)]
#[path = "tests/benchmark_timing_tests.rs"]
mod tests;
