#![allow(unsafe_code)]
use crate::control::remaining;
use crate::error::Outcome;
use crate::oracle::Visibility;
use crate::report::progress;
use crate::session::{Measure, Session};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

/// A case's endpoint trees: the host source and one directory per guest attachment.
pub struct Roots {
    pub source: PathBuf,
    pub guests: Vec<PathBuf>,
}

impl Roots {
    pub fn create(root: &Path, count: u64) -> Outcome<Self> {
        fs::create_dir_all(root.join("state"))?;
        let source = root.join("source");
        fs::create_dir_all(&source)?;
        let guests: Vec<PathBuf> = (0..count)
            .map(|index| root.join(format!("guest-{index}")))
            .collect();
        guests.iter().try_for_each(fs::create_dir_all)?;
        Ok(Self { source, guests })
    }
    pub fn all(&self) -> Vec<&Path> {
        std::iter::once(self.source.as_path())
            .chain(self.guests.iter().map(PathBuf::as_path))
            .collect()
    }
    pub fn attachments(&self) -> Vec<u64> {
        (0..self.guests.len() as u64).collect()
    }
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

/// A measured sync bounded by the session deadline, with the controller thread's CPU.
pub fn observed_sync(
    session: &mut Session,
    attachment: u64,
    on_start: Option<&mut dyn FnMut(Instant)>,
    extra: Value,
) -> Outcome<Value> {
    let cpu = thread_cpu_ns();
    let timeout_ms = match session.deadline {
        Some(deadline) => ((remaining(deadline)? * 1000.0) as u64).max(1),
        None => 600_000,
    };
    let allow_error = extra.get("allow_error") == Some(&json!(true));
    let mut extra = extra;
    if let Some(object) = extra.as_object_mut() {
        object.remove("allow_error");
    }
    let mut sample = session.measured(Measure {
        attachment,
        allow_error,
        timeout_ms: timeout_ms.min(3_600_000),
        extra,
        on_start,
    })?;
    sample["controller_thread_cpu_ns"] = json!(thread_cpu_ns() - cpu);
    Ok(sample)
}

/// One timed phase: its samples, the oracle time it spent and its wall time from the first sync.
#[derive(Default)]
pub struct Phase<'v> {
    pub indices: Vec<usize>,
    started: Option<Instant>,
    oracle_ns: u64,
    visibility: Option<&'v Visibility>,
}

impl<'v> Phase<'v> {
    pub fn watching(visibility: &'v Visibility) -> Self {
        Self {
            visibility: Some(visibility),
            ..Self::default()
        }
    }

    fn start(&mut self, origin: Instant) {
        if self.started.is_none() {
            self.started = Some(origin);
            if let Some(visibility) = self.visibility {
                visibility.start(origin);
            }
        }
    }

    pub fn sync(
        &mut self,
        session: &mut Session,
        samples: &mut Vec<Value>,
        attachment: u64,
        extra: Value,
    ) -> Outcome<Value> {
        // The origin and visibility start at the sync's own start, while the sync is still running.
        let (visibility, started) = (self.visibility, &mut self.started);
        let mut record = |origin: Instant| {
            if started.is_none() {
                *started = Some(origin);
                if let Some(visibility) = visibility {
                    visibility.start(origin);
                }
            }
        };
        let sample = observed_sync(session, attachment, Some(&mut record), extra)?;
        self.indices.push(samples.len());
        samples.push(sample.clone());
        Ok(sample)
    }

    /// Times an oracle step against this phase.
    pub fn check<T>(&mut self, operation: impl FnOnce() -> Outcome<T>) -> Outcome<T> {
        progress(Some("verification"), json!({}));
        let started = Instant::now();
        self.start(started);
        let result = operation();
        self.oracle_ns += started.elapsed().as_nanos() as u64;
        result
    }

    pub fn finish(&self, samples: &[Value]) -> Value {
        let sync: u64 = self
            .indices
            .iter()
            .map(|index| samples[*index]["wall_ns"].as_u64().unwrap_or_default())
            .sum();
        let total = self
            .started
            .map_or(0, |started| started.elapsed().as_nanos() as u64);
        json!({"sync_wall_ns": sync, "oracle_wall_ns": self.oracle_ns, "total_wall_ns": total, "sample_indices": self.indices})
    }
}
