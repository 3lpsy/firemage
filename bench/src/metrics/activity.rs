use super::batch_timing::BatchTiming;
use super::datagram::{MAX_DATAGRAM, Received, accept};
use crate::control::join_within;
use crate::error::{Failure, Outcome};
use crate::jsonio::is_keyed_by;
use crate::report::progress;
use serde_json::{Value, json};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::net::UnixDatagram;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// Receives the probe's activity datagrams for the current sync, with an advisory installation ETA.
pub struct ActivityReceiver {
    receiver: Arc<UnixDatagram>,
    sender: Option<UnixDatagram>,
    state: Arc<Mutex<Received>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    pub batch: Option<Arc<BatchTiming>>,
}

impl ActivityReceiver {
    pub fn new(batch_mode: Option<&str>) -> Outcome<Self> {
        let (receiver, sender) = UnixDatagram::pair()?;
        receiver.set_read_timeout(Some(Duration::from_millis(200)))?;
        Ok(Self {
            receiver: Arc::new(receiver),
            sender: Some(sender),
            state: Arc::default(),
            stop: Arc::default(),
            thread: None,
            batch: batch_mode.map(|mode| Arc::new(BatchTiming::new(mode))),
        })
    }

    /// The descriptor the probe inherits; the parent closes its copy once the child holds it.
    pub fn sender_fd(&self) -> RawFd {
        self.sender.as_ref().map(AsRawFd::as_raw_fd).unwrap_or(-1)
    }

    pub fn start(&mut self) {
        self.sender = None;
        let (receiver, state, stop, batch) = (
            Arc::clone(&self.receiver),
            Arc::clone(&self.state),
            Arc::clone(&self.stop),
            self.batch.clone(),
        );
        self.thread = Some(thread::spawn(move || {
            let mut buffer = vec![0u8; MAX_DATAGRAM + 1];
            while !stop.load(Ordering::SeqCst) {
                match receiver.recv(&mut buffer) {
                    Ok(length) => {
                        if let Err(error) = accept(&state, batch.as_deref(), &buffer[..length]) {
                            let rejected = {
                                let mut guard = state.lock().unwrap_or_else(|p| p.into_inner());
                                guard.rejected += 1;
                                guard.rejected
                            };
                            if let Some(batch) = &batch {
                                batch.fail(&format!("rejected telemetry: {}", error.message));
                            }
                            progress(None, json!({"activity_rejected": rejected}));
                        }
                    }
                    Err(error)
                        if matches!(
                            error.kind(),
                            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                        ) =>
                    {
                        continue;
                    }
                    Err(error) => {
                        if !stop.load(Ordering::SeqCst) {
                            let message: String = error.to_string().chars().take(512).collect();
                            state.lock().unwrap_or_else(|p| p.into_inner()).error =
                                Some(message.clone());
                            if let Some(batch) = &batch {
                                batch.fail(&format!("telemetry receiver failed: {message}"));
                            }
                            progress(None, json!({"activity_error": message}));
                        }
                        return;
                    }
                }
            }
        }));
    }

    /// Starts a new sync's telemetry window for request `request` on `attachment`.
    pub fn begin(&self, request: &str, attachment: u64) {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        *state = Received {
            rejected: state.rejected,
            error: state.error.clone(),
            identity: Some((request.to_owned(), attachment)),
            ..Received::default()
        };
        progress(
            None,
            json!({"request_id": request, "attachment": attachment, "activity": null,
            "activity_received_ns": null, "activity_available": true}),
        );
    }

    pub fn snapshot(&self) -> Value {
        let state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        json!({"latest": state.latest, "rejected": state.rejected, "error": state.error, "accepted": state.accepted, "health": state.health})
    }

    /// Records the probe's terminal send health after waiting briefly for in-flight datagrams.
    pub fn finish(&self, health: Option<&Value>, timeout: f64) -> Outcome<Value> {
        let health = health
            .and_then(Value::as_object)
            .filter(|health| {
                is_keyed_by(health, &["observations", "sent", "dropped", "error"])
                    && ["observations", "sent", "dropped"]
                        .iter()
                        .all(|key| health[*key].is_u64())
                    && wide(&health["sent"]) + wide(&health["dropped"])
                        <= wide(&health["observations"])
                    && (health["error"].is_null()
                        || health["error"]
                            .as_str()
                            .is_some_and(|text| text.chars().count() <= 4096))
            })
            .ok_or_else(|| Failure::failed("invalid terminal activity health"))?;
        let sent = health["sent"].as_u64().unwrap_or_default();
        let deadline = Instant::now() + Duration::from_secs_f64(timeout.clamp(0.0, 0.25));
        while self
            .state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .accepted
            < sent
            && Instant::now() < deadline
        {
            thread::sleep(Duration::from_millis(10));
        }
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        let mut recorded = Value::Object(health.clone());
        recorded["drain_complete"] = json!(state.accepted == sent);
        state.health = Some(recorded.clone());
        drop(state);
        progress(None, json!({"activity_health": recorded}));
        Ok(self.snapshot())
    }

    pub fn close(&mut self) -> Outcome<()> {
        self.stop.store(true, Ordering::SeqCst);
        self.sender = None;
        if let Some(thread) = self.thread.take() {
            join_within(thread, Duration::from_secs(2), "activity receiver")?;
        }
        Ok(())
    }
}

impl Drop for ActivityReceiver {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

/// A JSON counter widened so sums of two u64 values cannot wrap.
fn wide(value: &Value) -> u128 {
    value.as_u64().map_or(0, u128::from)
}
