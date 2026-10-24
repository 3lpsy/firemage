use super::{FileFlushes, STORE, Store, snapshot::Completed};
use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering},
    },
    time::Instant,
};

#[derive(Clone, Copy)]
pub(crate) enum Phase {
    Preflight,
    Reserve,
    Prepare,
    Flush,
    Publish,
    ParentFinish,
    Fallback,
    ErrorParent,
}
impl Phase {
    pub(super) const ALL: [Self; 8] = [
        Self::Preflight,
        Self::Reserve,
        Self::Prepare,
        Self::Flush,
        Self::Publish,
        Self::ParentFinish,
        Self::Fallback,
        Self::ErrorParent,
    ];
}
#[derive(Clone, Copy)]
pub(crate) enum Selection {
    Concurrent = 1,
    OneFile,
    Busy,
    SpawnFailed,
}

pub(crate) struct Recorder {
    store: Arc<Store>,
    started: Instant,
    phases: [AtomicU64; 8],
    file_ns: AtomicU64,
    file_calls: AtomicU64,
    file_errors: AtomicU64,
    file_unwinds: AtomicU64,
    saturated: AtomicBool,
    success: AtomicBool,
    path: AtomicU8,
    selection: AtomicU8,
    lanes: AtomicU8,
}
impl Recorder {
    pub(crate) fn begin(size: usize) -> Option<Self> {
        Self::with_store(STORE.get().cloned(), size)
    }
    pub(super) fn with_store(store: Option<Arc<Store>>, size: usize) -> Option<Self> {
        let store = store?;
        if !(1..=32).contains(&size) {
            store.invalid.store(true, Ordering::Relaxed);
            return None;
        }
        let started = Instant::now();
        if let Ok(mut totals) = store.totals.lock() {
            totals.begin(size);
        } else {
            return None;
        }
        Some(Self {
            store,
            started,
            phases: std::array::from_fn(|_| AtomicU64::new(0)),
            file_ns: AtomicU64::new(0),
            file_calls: AtomicU64::new(0),
            file_errors: AtomicU64::new(0),
            file_unwinds: AtomicU64::new(0),
            saturated: AtomicBool::new(false),
            success: AtomicBool::new(false),
            path: AtomicU8::new(0),
            selection: AtomicU8::new(0),
            lanes: AtomicU8::new(0),
        })
    }
    pub(crate) fn phase(&self, phase: Phase) -> Timer<'_> {
        Timer {
            recorder: self,
            target: &self.phases[phase as usize],
            started: Instant::now(),
        }
    }
    pub(crate) fn select(&self, selection: Selection, lanes: usize) {
        if !(1..=4).contains(&lanes) || self.selection.load(Ordering::Relaxed) != 0 {
            self.store.invalid.store(true, Ordering::Relaxed);
            return;
        }
        self.lanes.store(lanes as u8, Ordering::Relaxed);
        self.selection.store(selection as u8, Ordering::Relaxed);
    }
    pub(crate) fn prepared(&self) {
        self.path.store(1, Ordering::Relaxed);
    }
    pub(crate) fn fallback(&self) {
        self.path.store(2, Ordering::Relaxed);
    }
    pub(crate) fn succeeded(&self) {
        self.success.store(true, Ordering::Relaxed);
    }
    pub(crate) fn file_flush(&self, flush: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
        self.add(&self.file_calls, 1);
        let mut timer = FileTimer {
            timer: Timer {
                recorder: self,
                target: &self.file_ns,
                started: Instant::now(),
            },
            returned: false,
        };
        let result = flush();
        timer.returned = true;
        if result.is_err() {
            self.add(&self.file_errors, 1);
        }
        result
    }
    fn add(&self, target: &AtomicU64, amount: u64) {
        let before = target
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |old| {
                Some(old.saturating_add(amount))
            })
            .unwrap_or_else(|old| old);
        if before.checked_add(amount).is_none() {
            self.saturated.store(true, Ordering::Relaxed);
        }
    }
    fn elapsed(&self, started: Instant) -> u64 {
        let nanos = started.elapsed().as_nanos();
        if nanos > u64::MAX as u128 {
            self.saturated.store(true, Ordering::Relaxed);
        }
        nanos.min(u64::MAX as u128) as u64
    }
}
impl Drop for Recorder {
    fn drop(&mut self) {
        let wall_ns = self.elapsed(self.started);
        let done = Completed {
            wall_ns,
            phases: self
                .phases
                .each_ref()
                .map(|value| value.load(Ordering::Relaxed)),
            file_flushes: FileFlushes {
                calls: self.file_calls.load(Ordering::Relaxed),
                returned_errors: self.file_errors.load(Ordering::Relaxed),
                unwinds: self.file_unwinds.load(Ordering::Relaxed),
                wall_ns_sum: self.file_ns.load(Ordering::Relaxed),
            },
            selection: match self.selection.load(Ordering::Relaxed) {
                1 => Some(Selection::Concurrent),
                2 => Some(Selection::OneFile),
                3 => Some(Selection::Busy),
                4 => Some(Selection::SpawnFailed),
                _ => None,
            },
            lanes: self.lanes.load(Ordering::Relaxed),
            path: self.path.load(Ordering::Relaxed),
            success: self.success.load(Ordering::Relaxed),
            saturated: self.saturated.load(Ordering::Relaxed),
        };
        if let Ok(mut totals) = self.store.totals.lock()
            && totals.finish(done)
        {
            self.store.invalid.store(true, Ordering::Relaxed);
        }
    }
}

pub(crate) struct Timer<'a> {
    recorder: &'a Recorder,
    target: &'a AtomicU64,
    started: Instant,
}
impl Drop for Timer<'_> {
    fn drop(&mut self) {
        self.recorder
            .add(self.target, self.recorder.elapsed(self.started));
    }
}
struct FileTimer<'a> {
    timer: Timer<'a>,
    returned: bool,
}
impl Drop for FileTimer<'_> {
    fn drop(&mut self) {
        if !self.returned {
            self.timer
                .recorder
                .add(&self.timer.recorder.file_unwinds, 1);
        }
    }
}
