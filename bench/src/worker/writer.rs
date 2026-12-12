use super::tracker::Key;
use serde_json::{Value, json};

/// The five counters each writer observation carries and its peaks track.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counters {
    pub rss_bytes: u64,
    pub virtual_bytes: u64,
    pub threads: u64,
    pub kernel_peak_rss_bytes: u64,
    pub kernel_peak_virtual_bytes: u64,
}

impl Counters {
    pub(super) fn raise(&mut self, other: &Self) {
        self.rss_bytes = self.rss_bytes.max(other.rss_bytes);
        self.virtual_bytes = self.virtual_bytes.max(other.virtual_bytes);
        self.threads = self.threads.max(other.threads);
        self.kernel_peak_rss_bytes = self.kernel_peak_rss_bytes.max(other.kernel_peak_rss_bytes);
        self.kernel_peak_virtual_bytes = self
            .kernel_peak_virtual_bytes
            .max(other.kernel_peak_virtual_bytes);
    }
    pub(super) fn value(&self) -> Value {
        json!({"rss_bytes": self.rss_bytes, "virtual_bytes": self.virtual_bytes, "threads": self.threads,
            "kernel_peak_rss_bytes": self.kernel_peak_rss_bytes, "kernel_peak_virtual_bytes": self.kernel_peak_virtual_bytes})
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Observation {
    pub(super) observed_monotonic_ns: u64,
    pub(super) counters: Counters,
}

impl Observation {
    pub(super) fn value(&self) -> Value {
        let mut value = self.counters.value();
        value["observed_monotonic_ns"] = json!(self.observed_monotonic_ns);
        value
    }
}

pub(super) struct Writer {
    pub(super) key: Key,
    pub(super) policy: Option<Value>,
    pub(super) initial: Option<Observation>,
    pub(super) latest: Option<Observation>,
    pub(super) final_: Option<Observation>,
    pub(super) peaks: Counters,
    pub(super) samples: u64,
    pub(super) exited: bool,
}

impl Writer {
    pub(super) fn value(&self) -> Value {
        let observation =
            |slot: &Option<Observation>| slot.as_ref().map_or(Value::Null, Observation::value);
        json!({"pid": self.key.0, "proc_starttime": self.key.1, "policy": self.policy, "initial": observation(&self.initial),
            "latest": observation(&self.latest), "final": observation(&self.final_), "peaks": self.peaks.value(),
            "samples": self.samples, "exited": self.exited})
    }
}
