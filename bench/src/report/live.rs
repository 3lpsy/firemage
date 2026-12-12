#![allow(unsafe_code)]
use crate::error::{Failure, Outcome};
use crate::jsonio::encoded;
use serde_json::{Map, Value, json};
use std::fs;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const RESET_ON_GENERATION: [&str; 15] = [
    "activity",
    "activity_received_ns",
    "activity_age_ns",
    "activity_error",
    "activity_rejected",
    "activity_health",
    "request_id",
    "attachment",
    "attempt",
    "processes",
    "processes_received_ns",
    "error",
    "batch_timing",
    "worker_status",
    "worker_memory",
];

struct State {
    path: PathBuf,
    value: Map<String, Value>,
    deadline: Option<Instant>,
    started: Instant,
    stage_started: Instant,
    sequence: u64,
}

static LIVE: Mutex<Option<State>> = Mutex::new(None);

/// Monotonic nanoseconds on the same clock the probe and Python used for live fields.
pub fn monotonic_ns() -> u64 {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: writes into a valid timespec.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut time) };
    time.tv_sec as u64 * 1_000_000_000 + time.tv_nsec as u64
}

/// Updates the heartbeat: a new stage restarts its clock, and generation clears per-sync fields.
pub fn progress(stage: Option<&str>, fields: Value) {
    let mut guard = LIVE.lock().unwrap_or_else(|poison| poison.into_inner());
    let Some(state) = guard.as_mut() else { return };
    if stage == Some("generation") {
        for key in RESET_ON_GENERATION {
            state.value.remove(key);
        }
    }
    if let Some(stage) = stage
        && state.value.get("stage").and_then(Value::as_str) != Some(stage)
    {
        state.stage_started = Instant::now();
        state.value.insert("stage".into(), json!(stage));
    }
    if let Value::Object(fields) = fields {
        state.value.extend(fields);
    }
}

/// Sets or clears the deadline the heartbeat reports as `remaining_seconds`.
pub fn progress_deadline(deadline: Option<Instant>) {
    if let Some(state) = LIVE
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .as_mut()
    {
        state.deadline = deadline;
    }
}

fn write(state: &mut State) -> Outcome<()> {
    let now = Instant::now();
    state.sequence += 1;
    let mut value = state.value.clone();
    value.insert("sequence".into(), json!(state.sequence));
    value.insert("observed_monotonic_ns".into(), json!(monotonic_ns()));
    value.insert(
        "elapsed_ns".into(),
        json!((now - state.started).as_nanos() as u64),
    );
    value.insert(
        "stage_elapsed_ns".into(),
        json!((now - state.stage_started).as_nanos() as u64),
    );
    let remaining = state
        .deadline
        .map(|deadline| deadline.saturating_duration_since(now).as_secs_f64());
    value.insert("remaining_seconds".into(), json!(remaining));
    if let Some(received) = value.get("activity_received_ns").and_then(Value::as_u64) {
        value.insert(
            "activity_age_ns".into(),
            json!(monotonic_ns().saturating_sub(received)),
        );
    }
    let raw = encoded(&Value::Object(value));
    if raw.len() > 32768 {
        return Err(Failure::failed("live benchmark evidence exceeds 32 KiB"));
    }
    let temporary = state.path.with_extension("new");
    let mut output = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o644)
        .open(&temporary)?;
    output.write_all(&raw)?;
    fs::rename(&temporary, &state.path)?;
    Ok(())
}

/// A bounded heartbeat file written every five seconds, independent of a blocking probe.
pub struct LiveProgress {
    stop: Arc<AtomicBool>,
    error: Arc<Mutex<Option<String>>>,
    thread: Option<JoinHandle<()>>,
}

impl LiveProgress {
    pub fn start(path: PathBuf, scope: Value) -> Outcome<Self> {
        let mut value = Map::from_iter([
            ("schema".into(), json!(1)),
            ("sequence".into(), json!(0)),
            ("stage".into(), json!("setup")),
        ]);
        if let Value::Object(scope) = scope {
            value.extend(scope);
        }
        let now = Instant::now();
        let mut state = State {
            path,
            value,
            deadline: None,
            started: now,
            stage_started: now,
            sequence: 0,
        };
        write(&mut state)?;
        *LIVE.lock().unwrap_or_else(|poison| poison.into_inner()) = Some(state);
        let (stop, error) = (Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new(None)));
        let (thread_stop, thread_error) = (Arc::clone(&stop), Arc::clone(&error));
        let thread = thread::spawn(move || {
            while !thread_stop.load(Ordering::SeqCst) {
                for _ in 0..50 {
                    if thread_stop.load(Ordering::SeqCst) {
                        return;
                    }
                    thread::sleep(Duration::from_millis(100));
                }
                let mut guard = LIVE.lock().unwrap_or_else(|poison| poison.into_inner());
                if let Some(state) = guard.as_mut()
                    && let Err(failure) = write(state)
                {
                    *thread_error
                        .lock()
                        .unwrap_or_else(|poison| poison.into_inner()) =
                        Some(failure.message.chars().take(512).collect());
                    return;
                }
            }
        });
        Ok(Self {
            stop,
            error,
            thread: Some(thread),
        })
    }

    /// Stops the writer, writes the final heartbeat and reports a writer failure.
    pub fn close(mut self) -> Outcome<()> {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            thread
                .join()
                .map_err(|_| Failure::failed("live evidence observer did not stop"))?;
        }
        let mut state = LIVE
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take();
        if let Some(error) = self
            .error
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take()
        {
            return Err(Failure::failed(format!(
                "live evidence observer failed: {error}"
            )));
        }
        match state.as_mut() {
            Some(state) => write(state),
            None => Ok(()),
        }
    }
}
