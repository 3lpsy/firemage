use firemage_mount_types::Limits;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Default, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ObservedWork {
    pub entries: u64,
    pub bytes: u64,
}

#[path = "budget/credit.rs"]
mod credit;

#[cfg(test)]
#[path = "tests/budget_file_tests.rs"]
mod file_tests;
#[cfg(test)]
#[path = "tests/budget_tests.rs"]
mod tests;

struct Budget {
    clock: crate::budget_clock::Clock,
    caller: Option<Instant>,
    rate: u64,
    limits: Limits,
    credit: BTreeMap<String, credit::Credit>,
    total: ObservedWork,
    durable_files: u64,
}

/// A pass and its retries share actual-work credit, cancellation and one caller deadline.
#[derive(Clone)]
pub struct OperationContext {
    budget: Arc<Mutex<Budget>>,
    pub(crate) activity: Arc<Mutex<crate::activity::Activity>>,
    cancelled: Arc<AtomicBool>,
    priority: Arc<AtomicBool>,
    role: String,
}

impl OperationContext {
    pub fn new(limits: &Limits, caller: Option<Instant>) -> io::Result<Self> {
        limits.ensure_valid().map_err(io::Error::other)?;
        Ok(Self {
            budget: Arc::new(Mutex::new(Budget {
                clock: crate::budget_clock::Clock::Absolute(Instant::now()),
                caller,
                rate: limits.max_bytes_per_second,
                limits: limits.clone(),
                credit: BTreeMap::new(),
                total: ObservedWork::default(),
                durable_files: 0,
            })),
            activity: Default::default(),
            cancelled: Default::default(),
            priority: Default::default(),
            role: "endpoint".into(),
        })
    }

    /// Server RPCs share cumulative active time; caller contexts remain absolute.
    pub fn active_server(limits: &Limits) -> io::Result<Self> {
        let context = Self::new(limits, None)?;
        context
            .budget
            .lock()
            .map_err(|_| io::Error::other("mount budget lock failed"))?
            .clock = crate::budget_clock::Clock::active();
        Ok(context)
    }

    pub fn pause(&self) -> io::Result<()> {
        self.ensure_not_cancelled()?;
        let mut budget = self
            .budget
            .lock()
            .map_err(|_| io::Error::other("mount budget lock failed"))?;
        let allowance = budget.allowance()?;
        budget.clock.pause(Instant::now(), allowance)
    }
    pub fn resume(&self) -> io::Result<()> {
        self.ensure_not_cancelled()?;
        let mut budget = self
            .budget
            .lock()
            .map_err(|_| io::Error::other("mount budget lock failed"))?;
        let allowance = budget.allowance()?;
        budget.clock.resume(Instant::now(), allowance)
    }

    pub fn scoped(&self, role: &str) -> Self {
        Self {
            role: role.chars().take(32).collect(),
            ..self.clone()
        }
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }
    pub fn request_yield(&self) {
        self.priority.store(true, Ordering::Release);
    }
    pub fn is_yield_requested(&self) -> bool {
        self.priority.load(Ordering::Acquire)
    }

    pub fn observe(&self, key: &str, work: ObservedWork) -> io::Result<()> {
        self.observe_credit(key, work, None)
    }

    pub fn observe_entry(
        &self,
        phase: &str,
        path: &firemage_mount_types::RelativePath,
        entry: &firemage_mount_types::Entry,
    ) -> io::Result<()> {
        use sha2::{Digest, Sha256};
        let bytes = match entry.kind {
            firemage_mount_types::EntryKind::File { size, .. } => size,
            _ => 0,
        };
        let encoded = serde_json::to_vec(&(path, entry)).map_err(io::Error::other)?;
        self.observe_credit(
            &format!("{phase}:{}", hex::encode(Sha256::digest(encoded))),
            ObservedWork { entries: 1, bytes },
            (phase == "apply").then_some((path, entry)),
        )
    }

    pub fn observed_work(&self) -> io::Result<ObservedWork> {
        self.budget
            .lock()
            .map(|budget| budget.total)
            .map_err(|_| io::Error::other("mount budget lock failed"))
    }

    pub fn deadline(&self) -> io::Result<Instant> {
        let budget = self
            .budget
            .lock()
            .map_err(|_| io::Error::other("mount budget lock failed"))?;
        let deadline = budget.clock.deadline(Instant::now(), budget.allowance()?)?;
        Ok(budget
            .caller
            .map_or(deadline, |caller| caller.min(deadline)))
    }

    fn ensure_not_cancelled(&self) -> io::Result<()> {
        if self.cancelled.load(Ordering::Acquire) {
            return Err(crate::work_interruption(crate::WorkInterruption::Canceled));
        }
        Ok(())
    }

    pub fn checkpoint(&self) -> io::Result<()> {
        self.ensure_not_cancelled()?;
        let budget = self
            .budget
            .lock()
            .map_err(|_| io::Error::other("mount budget lock failed"))?;
        let now = Instant::now();
        budget.clock.ensure_budget(now, budget.allowance()?)?;
        if budget.caller.is_some_and(|caller| now >= caller) {
            return Err(crate::work_interruption(
                crate::WorkInterruption::BudgetExhausted,
            ));
        }
        Ok(())
    }
}

impl Budget {
    fn allowance(&self) -> io::Result<Duration> {
        let seconds = 30u64
            .checked_add(self.total.entries.div_ceil(1000))
            .and_then(|value| {
                self.total
                    .bytes
                    .checked_mul(2)
                    .and_then(|bytes| value.checked_add(bytes.div_ceil(self.rate)))
            })
            .ok_or_else(|| io::Error::other("mount work allowance overflow"))?;
        // Durable inode work needs time even when files carry almost no payload.
        let file_millis = self
            .durable_files
            .checked_mul(10)
            .ok_or_else(|| io::Error::other("mount work allowance overflow"))?;
        Duration::from_secs(seconds)
            .checked_add(Duration::from_millis(file_millis))
            .ok_or_else(|| io::Error::other("mount work allowance overflow"))
    }
}
