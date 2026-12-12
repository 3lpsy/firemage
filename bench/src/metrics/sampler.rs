use super::proc::ProcessRecord;
use super::sampling::State;
use crate::control::join_within;
use crate::error::Outcome;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

/// A sampled root: its pid, accounting role and optional start time pin.
#[derive(Clone, Debug)]
pub struct Root {
    pub pid: i32,
    pub role: String,
    pub start: Option<u64>,
}

/// Receives every sampled record, as the worker memory tracker does.
pub trait Observer: Send {
    fn observe(&mut self, record: &ProcessRecord);
    fn live(&self) -> Option<Value> {
        None
    }
}

/// Samples owned process trees every 20 ms, plus spool storage every 5 s, until finished.
pub struct Sampler {
    state: Arc<Mutex<State>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Sampler {
    pub fn start(
        roots: Vec<Root>,
        spool: Option<PathBuf>,
        observer: Option<Box<dyn Observer>>,
    ) -> Self {
        let mut state = State {
            roots,
            spool,
            initial: HashMap::new(),
            latest: HashMap::new(),
            roles: HashMap::new(),
            peaks: BTreeMap::new(),
            spool_peak: (0, 0),
            samples: 0,
            spool_samples: 0,
            last_spool: None,
            last_live: None,
            overhead_ns: 0,
            observer,
        };
        state.sample(true, false);
        let (state, stop) = (
            Arc::new(Mutex::new(state)),
            Arc::new(AtomicBool::new(false)),
        );
        let (thread_state, thread_stop) = (Arc::clone(&state), Arc::clone(&stop));
        let thread = thread::spawn(move || {
            while !thread_stop.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(20));
                thread_state
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .sample(false, false);
            }
        });
        Self {
            state,
            stop,
            thread: Some(thread),
        }
    }

    /// Stops sampling, takes one final sample including the spool and returns the summary.
    pub fn finish(mut self) -> Outcome<Value> {
        self.stop.store(true, Ordering::SeqCst);
        let mut error = None;
        if let Some(thread) = self.thread.take() {
            match join_within(thread, Duration::from_secs(10), "process sampler") {
                Err(failure) if failure.message.contains("panicked") => {
                    error = Some("process sampler panicked")
                }
                Err(failure) => return Err(failure),
                Ok(()) => {}
            }
        }
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        state.sample(false, true);
        Ok(state.summary(error))
    }
}

impl Drop for Sampler {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}
