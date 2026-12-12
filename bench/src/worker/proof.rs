use super::background::cancel_outstanding;
use super::tracker::Tracker;
use crate::metrics::Sampler;
use crate::oracle::{Options, Snapshot};
use crate::report::progress;
use crate::scenarios::Roots;
use crate::session::Session;
use serde_json::{Map, Value, json};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// What one diagnostic measures: the SDK oracle, its options and the shared writer tracker.
pub(super) struct Proof<'a> {
    pub(super) deadline: Instant,
    pub(super) roots: &'a Roots,
    pub(super) expected: &'a Snapshot,
    pub(super) options: &'a Options,
    pub(super) tracker: &'a Arc<Mutex<Tracker>>,
}

impl Proof<'_> {
    pub(super) fn lock(&self) -> std::sync::MutexGuard<'_, Tracker> {
        self.tracker
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }
}

/// The final writer evidence, recorded on every path so a failure still carries it.
pub(super) fn record_memory(proof: &Proof, result: &mut Map<String, Value>) {
    let memory = proof.lock().finish();
    result.insert("worker_memory".into(), memory.clone());
    progress(
        None,
        json!({"worker_memory": memory, "worker_status": null}),
    );
}

/// Cancels outstanding work, stops the probe, proves every bound writer exited and finishes sampling.
pub(super) fn cleanup(
    session: &mut Session,
    sampler: Option<Sampler>,
    proof: &Proof,
    result: &mut Map<String, Value>,
) -> Option<String> {
    // A stop or expired case must not cut short the cancellation and exit proofs.
    crate::control::cleanup(|| cleanup_steps(session, sampler, proof, result))
}

fn cleanup_steps(
    session: &mut Session,
    sampler: Option<Sampler>,
    proof: &Proof,
    result: &mut Map<String, Value>,
) -> Option<String> {
    let mut cleanup_error = None;
    if let Err(error) = cancel_outstanding(session) {
        proof
            .lock()
            .fail(&format!("background cancellation: {}", error.message));
    }
    let closed = session.close().and_then(|()| {
        let bound = proof.lock().bound.clone();
        bound
            .into_iter()
            .try_for_each(|key| proof.lock().ensure_exited(key))
    });
    if let Err(error) = closed {
        proof
            .lock()
            .fail(&format!("worker cleanup: {}", error.message));
        cleanup_error = Some(error.message);
    }
    if let Some(sampler) = sampler {
        match sampler.finish() {
            Ok(processes) => {
                if let Some(error) = processes.get("error").and_then(Value::as_str) {
                    proof.lock().fail(error);
                }
                result.insert("processes".into(), processes);
            }
            Err(error) => {
                proof
                    .lock()
                    .fail(&format!("worker sampler: {}", error.message));
                cleanup_error = cleanup_error.or(Some(error.message));
            }
        }
    }
    cleanup_error
}
