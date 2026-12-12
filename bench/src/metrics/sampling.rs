#![allow(unsafe_code)]
use super::proc::{ProcessRecord, child_role, descendants, process_record};
use super::sampler::{Observer, Root};
use crate::oracle::storage_bytes;
use crate::report::{monotonic_ns, progress};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Everything one sampler accumulates: first and latest records, roles, peaks and spool usage.
pub(super) struct State {
    pub(super) roots: Vec<Root>,
    pub(super) spool: Option<PathBuf>,
    pub(super) initial: HashMap<(i32, u64), ProcessRecord>,
    pub(super) latest: HashMap<(i32, u64), ProcessRecord>,
    pub(super) roles: HashMap<(i32, u64), String>,
    pub(super) peaks: BTreeMap<String, (u64, u64)>,
    pub(super) spool_peak: (u64, u64),
    pub(super) samples: u64,
    pub(super) spool_samples: u64,
    pub(super) last_spool: Option<Instant>,
    pub(super) last_live: Option<Instant>,
    pub(super) overhead_ns: u64,
    pub(super) observer: Option<Box<dyn Observer>>,
}

fn thread_cpu_ns() -> u64 {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: writes into a valid timespec.
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut time) };
    time.tv_sec as u64 * 1_000_000_000 + time.tv_nsec as u64
}

impl State {
    pub(super) fn sample(&mut self, initial: bool, force_spool: bool) {
        let started = thread_cpu_ns();
        let mut pending: Vec<(i32, String, Option<u64>)> = self
            .roots
            .iter()
            .map(|root| (root.pid, root.role.clone(), root.start))
            .collect();
        let mut seen = Vec::new();
        let mut current: BTreeMap<String, (u64, u64)> = BTreeMap::new();
        while let Some((pid, role, expected)) = pending.pop() {
            if seen.contains(&pid) {
                continue;
            }
            seen.push(pid);
            let Some(record) = process_record(pid)
                .filter(|record| expected.is_none_or(|start| start == record.start))
            else {
                continue;
            };
            let key = (pid, record.start);
            if let Some(observer) = self.observer.as_mut() {
                observer.observe(&record);
            }
            self.initial.entry(key).or_insert_with(|| {
                if initial {
                    record.clone()
                } else {
                    ProcessRecord {
                        cpu_ns: 0,
                        io: record
                            .io
                            .as_ref()
                            .map(|io| io.keys().map(|name| (name.clone(), 0)).collect()),
                        ..record.clone()
                    }
                }
            });
            let amount = current.entry(role.clone()).or_default();
            amount.0 += record.rss;
            amount.1 += record.vsize;
            self.latest.insert(key, record);
            self.roles.insert(key, role.clone());
            for child in descendants(pid) {
                let pinned = self.roots.iter().find(|root| root.pid == child);
                let child_role = pinned
                    .map(|root| root.role.clone())
                    .unwrap_or_else(|| child_role(child, &role));
                pending.push((child, child_role, pinned.and_then(|root| root.start)));
            }
        }
        for (role, (rss, vsize)) in current {
            let peak = self.peaks.entry(role).or_default();
            *peak = (peak.0.max(rss), peak.1.max(vsize));
        }
        let due = |last: Option<Instant>| {
            last.is_none_or(|last| last.elapsed() >= Duration::from_secs(5))
        };
        if let Some(spool) = &self.spool
            && (force_spool || due(self.last_spool))
        {
            let bytes = storage_bytes(spool);
            let logical = bytes["logical_bytes"].as_u64().unwrap_or_default();
            let allocated = bytes["allocated_bytes"].as_u64().unwrap_or_default();
            self.spool_peak = (
                self.spool_peak.0.max(logical),
                self.spool_peak.1.max(allocated),
            );
            self.last_spool = Some(Instant::now());
            self.spool_samples += 1;
        }
        self.samples += 1;
        if due(self.last_live) {
            progress(
                None,
                json!({"processes": self.summary(None), "processes_received_ns": monotonic_ns()}),
            );
            if let Some(memory) = self.observer.as_ref().and_then(|observer| observer.live()) {
                progress(None, json!({"worker_memory": memory}));
            }
            self.last_live = Some(Instant::now());
        }
        self.overhead_ns += thread_cpu_ns().saturating_sub(started);
    }

    pub(super) fn summary(&self, error: Option<&str>) -> Value {
        let mut roles: BTreeMap<String, (Map<String, Value>, bool)> = BTreeMap::new();
        for (key, last) in &self.latest {
            let (first, role) = (&self.initial[key], &self.roles[key]);
            let peak = self.peaks.get(role).copied().unwrap_or_default();
            let (output, complete) = roles.entry(role.clone()).or_insert_with(|| {
                (
                    serde_json::Map::from_iter([
                        ("cpu_ns".into(), json!(0)),
                        ("io".into(), json!({})),
                        ("peak_rss_bytes".into(), json!(peak.0)),
                        ("peak_virtual_bytes".into(), json!(peak.1)),
                    ]),
                    true,
                )
            });
            let cpu = output["cpu_ns"].as_u64().unwrap_or_default()
                + last.cpu_ns.saturating_sub(first.cpu_ns);
            output.insert("cpu_ns".into(), json!(cpu));
            let (Some(last_io), Some(first_io)) = (&last.io, &first.io) else {
                *complete = false;
                continue;
            };
            let Some(io) = output.get_mut("io").and_then(Value::as_object_mut) else {
                *complete = false;
                continue;
            };
            for (name, value) in last_io {
                let total = io.get(name).and_then(Value::as_u64).unwrap_or_default()
                    + value.saturating_sub(*first_io.get(name).unwrap_or(&0));
                io.insert(name.clone(), json!(total));
            }
        }
        let roles: Map<String, Value> = roles
            .into_iter()
            .map(|(role, (mut output, complete))| {
                if !complete {
                    output.insert("io".into(), Value::Null);
                }
                (role, Value::Object(output))
            })
            .collect();
        let spool = self.spool.as_ref().map(
            |_| json!({"logical_bytes": self.spool_peak.0, "allocated_bytes": self.spool_peak.1}),
        );
        json!({"roles": roles, "samples": self.samples, "target_interval_ns": 20_000_000, "spool_peak": spool,
            "spool_interval_ns": 5_000_000_000u64, "spool_samples": self.spool_samples, "sampler_cpu_ns": self.overhead_ns,
            "error": error, "scope": "approximate sampled peaks; spool walks pause process sampling; short-lived unsampled work is unavailable"})
    }
}
