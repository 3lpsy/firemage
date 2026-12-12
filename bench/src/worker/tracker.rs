use super::procfs::{ProcError, ProcFs};
use super::writer::{Counters, Observation, Writer};
use crate::metrics::{Observer, ProcessRecord};
use crate::report::monotonic_ns;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

pub type Key = (i32, u64);

/// Bounded evidence for the exact confined writers, fed by the process sampler.
pub struct Tracker {
    pub(super) proc: ProcFs,
    pub(super) checked: HashMap<Key, u64>,
    pub(super) writers: Vec<Writer>,
    pub bound: Vec<Key>,
    pub(super) reasons: Vec<String>,
}

impl Tracker {
    pub fn new(proc: ProcFs) -> Self {
        Self {
            proc,
            checked: HashMap::new(),
            writers: Vec::new(),
            bound: Vec::new(),
            reasons: Vec::new(),
        }
    }

    pub(super) fn writer(&mut self, key: Key) -> Option<&mut Writer> {
        self.writers.iter_mut().find(|writer| writer.key == key)
    }

    pub fn fail(&mut self, error: &str) {
        let reason: String = error.chars().take(256).collect();
        if !self.reasons.contains(&reason) && self.reasons.len() < 8 {
            self.reasons.push(reason);
        }
    }

    /// Records one sampled process; only the exact writer command line is tracked.
    pub fn observe(&mut self, record: &ProcessRecord, force: bool, ready: bool) {
        let key = (record.pid, record.start);
        match self.observe_checked(record, force, ready) {
            Ok(()) => {}
            Err(ProcError::Gone) => {
                if self
                    .writer(key)
                    .is_some_and(|writer| writer.final_.is_none())
                {
                    self.fail("confined writer disappeared before its final observation");
                }
            }
            Err(ProcError::Invalid(message)) => self.fail(&message),
        }
    }

    fn observe_checked(
        &mut self,
        record: &ProcessRecord,
        force: bool,
        ready: bool,
    ) -> Result<(), ProcError> {
        let key = (record.pid, record.start);
        let now = monotonic_ns();
        let known = self.writers.iter().any(|writer| writer.key == key);
        let recheck = self
            .checked
            .get(&key)
            .is_none_or(|checked| !known && now.saturating_sub(*checked) >= 1_000_000_000);
        if recheck {
            if !self.checked.contains_key(&key) && self.checked.len() >= 128 {
                return Err(ProcError::Invalid(
                    "worker process discovery exceeded 128 identities".into(),
                ));
            }
            let writer = self.proc.is_writer(key.0)?;
            self.checked.insert(key, now);
            if !writer {
                return Ok(());
            }
            if self.writers.len() >= 2 {
                return Err(ProcError::Invalid(
                    "worker diagnostic observed an unexpected third writer".into(),
                ));
            }
            self.writers.push(Writer {
                key,
                policy: None,
                initial: None,
                latest: None,
                final_: None,
                peaks: Counters::default(),
                samples: 0,
                exited: false,
            });
        }
        let require_policy = ready || self.bound.contains(&key);
        let Some(writer) = self.writers.iter_mut().find(|writer| writer.key == key) else {
            return Ok(());
        };
        if writer.final_.is_some() {
            return Ok(());
        }
        let stale = writer
            .latest
            .is_none_or(|latest| now.saturating_sub(latest.observed_monotonic_ns) >= 1_000_000_000);
        let mut fresh = None;
        if force || stale {
            // Exec precedes confinement; bind after ready establishes the policy and thread baseline.
            let (policy, peaks) = self.proc.policy_and_peaks(key.0, require_policy)?;
            if self.proc.stat(key.0)?.start != key.1 {
                return Err(ProcError::Invalid(
                    "worker process identity changed while reading policy".into(),
                ));
            }
            if writer.policy.is_some() && writer.policy != policy {
                return Err(ProcError::Invalid(
                    "worker confinement changed during the diagnostic".into(),
                ));
            }
            let counters = Counters {
                rss_bytes: record.rss,
                virtual_bytes: record.vsize,
                threads: record.threads,
                kernel_peak_rss_bytes: peaks.rss_bytes,
                kernel_peak_virtual_bytes: peaks.virtual_bytes,
            };
            fresh = Some((
                policy,
                Observation {
                    observed_monotonic_ns: now,
                    counters,
                },
            ));
        }
        if let Some((policy, observation)) = fresh {
            let has_policy = policy.is_some();
            writer.policy = policy;
            writer.latest = Some(observation);
            if has_policy && writer.initial.is_none() {
                writer.initial = Some(observation);
            }
        }
        let Some(latest) = writer.latest else {
            return Ok(());
        };
        let current = Counters {
            rss_bytes: record.rss,
            virtual_bytes: record.vsize,
            threads: record.threads,
            ..latest.counters
        };
        writer.peaks.raise(&current);
        writer.samples += 1;
        Ok(())
    }
}

/// The tracker as a sampler observer; the diagnostic keeps its own handle to bind and checkpoint.
pub struct Shared(pub Arc<Mutex<Tracker>>);

impl Shared {
    pub fn lock(&self) -> std::sync::MutexGuard<'_, Tracker> {
        self.0.lock().unwrap_or_else(|poison| poison.into_inner())
    }
}

impl Observer for Shared {
    fn observe(&mut self, record: &ProcessRecord) {
        self.lock().observe(record, false, false);
    }
    fn live(&self) -> Option<Value> {
        Some(self.lock().evidence())
    }
}
