use super::tracker::{Key, Tracker};
use crate::control::{ensure_running, pause, remaining};
use crate::error::{Failure, Outcome};
use crate::report::{monotonic_ns, progress};
use crate::session::Session;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// One probe command bounded by 30 s and the case deadline, returning its `result`.
pub fn call(
    session: &mut Session,
    command: &str,
    deadline: Instant,
    arguments: Value,
) -> Outcome<Value> {
    let timeout = remaining(deadline)?.min(30.0);
    Ok(session
        .request(command, arguments, false, timeout)?
        .remove("result")
        .unwrap_or(Value::Null))
}

fn is_truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(flag)) => *flag,
        Some(Value::Number(number)) => number.as_f64() != Some(0.0),
        Some(Value::String(text)) => !text.is_empty(),
        Some(Value::Array(items)) => !items.is_empty(),
        Some(Value::Object(items)) => !items.is_empty(),
    }
}

fn bounded_json(value: &Value) -> String {
    serde_json::to_string(value)
        .unwrap_or_default()
        .chars()
        .take(2048)
        .collect()
}

/// A committed worker must report one live, connected, error-free attachment.
pub fn healthy(status: &Value) -> Outcome<()> {
    let worker = &status["worker"];
    let unhealthy = worker.get("attachments") != Some(&json!(1))
        || !is_truthy(worker.get("source_connected"))
        || [
            "source_failed",
            "error",
            "failed_attachments",
            "attachment_errors",
        ]
        .iter()
        .any(|key| is_truthy(worker.get(*key)))
        || worker.get("attachment_states") != Some(&json!({"guest-0": "live"}));
    if unhealthy {
        return Err(Failure::failed(format!(
            "committed worker is not healthy: {}",
            bounded_json(worker)
        )));
    }
    Ok(())
}

/// Publishes the worker's current status for the live heartbeat; it carries no operation ETA.
fn observed_status(
    session: &mut Session,
    deadline: Instant,
    operation: &str,
    sequence: u64,
) -> Outcome<()> {
    let status = call(session, "status", deadline, json!({}))?;
    let worker = &status["worker"];
    let active = worker
        .get("active_attachment")
        .cloned()
        .unwrap_or(Value::Null);
    let activity = if active == "guest-0" {
        worker.get("activity").cloned().unwrap_or(Value::Null)
    } else {
        Value::Null
    };
    let revision = worker
        .get("revision")
        .cloned()
        .ok_or_else(|| Failure::failed("worker status lacks its revision"))?;
    let error = is_truthy(worker.get("error")).then(|| {
        let text = worker["error"]
            .as_str()
            .map_or_else(|| worker["error"].to_string(), str::to_owned);
        text.chars().take(512).collect::<String>()
    });
    let value = json!({"schema": 1, "scope": "current-worker-status", "attachment": "guest-0", "operation_id": operation,
        "sequence": sequence, "observed_monotonic_ns": monotonic_ns(), "state": worker.pointer("/attachment_states/guest-0"),
        "revision": revision, "active_attachment": active, "activity": activity, "error": error});
    // Live status is evidence too: a malformed observation fails the diagnostic instead of publishing.
    super::status::validate_status(&value, Some(monotonic_ns()))?;
    progress(Some("sync"), json!({"worker_status": value}));
    Ok(())
}

/// One background synchronization, restarted while the worker yields, up to 64 admissions.
pub fn background_sync(session: &mut Session, deadline: Instant) -> Outcome<Value> {
    let started = Instant::now();
    let mut sample = json!({"wall_ns": 0, "resumed_passes": [], "probe": {"ok": false, "error": "worker did not return"}});
    let index = session.samples.len();
    session.samples.push(sample.clone());
    let outcome = admissions(session, deadline, &mut sample);
    sample["wall_ns"] = json!(started.elapsed().as_nanos() as u64);
    session.samples[index] = sample.clone();
    outcome.map(|()| sample)
}

fn admissions(session: &mut Session, deadline: Instant, sample: &mut Value) -> Outcome<()> {
    let (mut attempts, mut sequence, mut last_status) =
        (Vec::<Value>::new(), 0u64, None::<Instant>);
    for _ in 0..64 {
        ensure_running()?;
        let admitted = call(session, "background_start", deadline, json!({}))?;
        let operation = admitted
            .get("operation_id")
            .and_then(Value::as_str)
            .filter(|id| (1..=128).contains(&id.chars().count()))
            .ok_or_else(|| Failure::failed("invalid background operation identity"))?
            .to_owned();
        session.operations.insert(operation.clone(), 0);
        progress(
            Some("sync"),
            json!({"attempt": attempts.len() + 1, "worker_status": null}),
        );
        loop {
            ensure_running()?;
            remaining(deadline)?;
            if last_status.is_none_or(|last| last.elapsed() >= Duration::from_secs(1)) {
                sequence += 1;
                observed_status(session, deadline, &operation, sequence)?;
                last_status = Some(Instant::now());
            }
            let value = call(
                session,
                "poll",
                deadline,
                json!({"operation_id": operation}),
            )?;
            let done = value
                .get("done")
                .and_then(Value::as_bool)
                .ok_or_else(|| Failure::failed("invalid background completion response"))?;
            if !done {
                pause(remaining(deadline)?.min(0.25))?;
                continue;
            }
            let outcome = value.get("outcome").cloned().unwrap_or(Value::Null);
            attempts.push(outcome.clone());
            sample["probe"] = outcome.clone();
            sample["resumed_passes"] = json!(attempts[..attempts.len() - 1]);
            call(
                session,
                "acknowledge",
                deadline,
                json!({"operation_id": operation}),
            )?;
            session.operations.remove(&operation);
            let state = outcome
                .pointer("/result/worker_result/state")
                .and_then(Value::as_str);
            if state == Some("yielded") {
                break;
            }
            if state != Some("committed") || outcome.get("ok") != Some(&json!(true)) {
                return Err(Failure::failed(format!(
                    "background worker did not commit: {}",
                    bounded_json(&outcome)
                )));
            }
            return healthy(&call(session, "status", deadline, json!({}))?);
        }
    }
    Err(Failure::failed(
        "background synchronization exceeded 64 admissions",
    ))
}

/// Cancels and acknowledges every admitted operation within five seconds.
pub fn cancel_outstanding(session: &mut Session) -> Outcome<()> {
    let deadline = Instant::now() + Duration::from_secs(5);
    for operation in session.operations.keys().cloned().collect::<Vec<_>>() {
        call(
            session,
            "cancel",
            deadline,
            json!({"operation_id": operation}),
        )?;
        loop {
            let value = call(
                session,
                "poll",
                deadline,
                json!({"operation_id": operation}),
            )?;
            if value.get("done") == Some(&json!(true)) {
                call(
                    session,
                    "acknowledge",
                    deadline,
                    json!({"operation_id": operation}),
                )?;
                session.operations.remove(&operation);
                break;
            }
            std::thread::sleep(Duration::from_secs_f64(remaining(deadline)?.min(0.05)));
        }
    }
    Ok(())
}

/// Waits for the sampler to evidence exactly one new confined writer, then binds it.
pub fn bind_writer(tracker: &Arc<Mutex<Tracker>>, deadline: Instant) -> Outcome<Key> {
    loop {
        ensure_running()?;
        if let Some(key) = tracker
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .bind()?
        {
            return Ok(key);
        }
        std::thread::sleep(Duration::from_secs_f64(remaining(deadline)?.min(0.02)));
    }
}
