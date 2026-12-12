use super::batch_timing::BatchTiming;
use super::validate::validate_activity;
use crate::error::{Failure, Outcome};
use crate::jsonio::{is_keyed_by, json_line};
use crate::report::{monotonic_ns, progress};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::Mutex;

pub(super) const MAX_DATAGRAM: usize = 16384;
const WINDOW_NS: u64 = 30_000_000_000;

/// What the receiver thread has accepted for the current sync's telemetry window.
#[derive(Default)]
pub(super) struct Received {
    pub(super) identity: Option<(String, u64)>,
    pub(super) latest: Option<Value>,
    pub(super) sequence: u64,
    pub(super) rejected: u64,
    pub(super) error: Option<String>,
    pub(super) accepted: u64,
    pub(super) health: Option<Value>,
    pub(super) window: VecDeque<(Option<u64>, u64, u64)>,
}

pub(super) fn accept(
    state: &Mutex<Received>,
    batch: Option<&BatchTiming>,
    data: &[u8],
) -> Outcome<()> {
    if data.len() > MAX_DATAGRAM {
        return Err(Failure::failed("truncated or oversized telemetry datagram"));
    }
    let value = Value::Object(json_line(&[data, b"\n"].concat(), MAX_DATAGRAM + 1)?);
    if value["type"] == "batch-timing"
        && let Some(batch) = batch
    {
        return batch.accept(&value);
    }
    let fields = [
        "schema",
        "type",
        "request_id",
        "attachment",
        "sequence",
        "elapsed_ns",
        "activity",
    ];
    let valid = value
        .as_object()
        .is_some_and(|object| is_keyed_by(object, &fields))
        && value["schema"].as_u64() == Some(1)
        && value["type"] == "activity"
        && ["attachment", "sequence", "elapsed_ns"]
            .iter()
            .all(|key| value[*key].is_u64())
        && value["sequence"] != 0
        && value["activity"].is_object();
    if !valid {
        return Err(Failure::failed("invalid activity datagram"));
    }
    let mut state = state.lock().unwrap_or_else(|p| p.into_inner());
    let identity = (
        value["request_id"].as_str().unwrap_or_default().to_owned(),
        value["attachment"].as_u64().unwrap_or_default(),
    );
    let sequence = value["sequence"].as_u64().unwrap_or_default();
    if state.identity.as_ref() != Some(&identity) || sequence <= state.sequence {
        return Err(Failure::failed("stale or mismatched activity datagram"));
    }
    if state
        .latest
        .as_ref()
        .is_some_and(|latest| value["elapsed_ns"].as_u64() < latest["elapsed_ns"].as_u64())
    {
        return Err(Failure::failed("regressing activity clock"));
    }
    let activity = &value["activity"];
    validate_activity(activity)?;
    let completed = activity["operations_completed"]
        .as_u64()
        .unwrap_or_default();
    let total = activity.get("operations_total").and_then(Value::as_u64);
    let now = monotonic_ns();
    let installation = matches!(activity["phase"].as_str(), Some("staging" | "applying"));
    let restart = state
        .window
        .back()
        .is_some_and(|last| last.0 != total || completed < last.2);
    if !installation || restart {
        state.window.clear();
    }
    if installation {
        state.window.push_back((total, now, completed));
    }
    while state.window.len() > 2 && now - state.window[1].1 >= WINDOW_NS {
        state.window.pop_front();
    }
    let (duration, delta) = state.window.front().map_or((0.0, 0), |first| {
        (
            (now - first.1) as f64 / 1e9,
            completed.saturating_sub(first.2),
        )
    });
    let rate = (installation && duration >= 30.0 && delta > 0).then(|| delta as f64 / duration);
    let eta = match (total, rate) {
        (Some(total), Some(rate)) => Some(total.saturating_sub(completed) as f64 / rate),
        _ => None,
    };
    let reason = eta
        .is_none()
        .then_some("requires a stable total and 30 seconds of positive progress");
    let estimate = json!({"operations_per_second": rate, "remaining_pass_seconds": eta,
        "scope": "advisory current-pass installation operations only", "reason": reason});
    state.sequence = sequence;
    state.accepted += 1;
    let mut latest = value.clone();
    latest["received_monotonic_ns"] = json!(now);
    latest["estimate"] = estimate;
    state.latest = Some(latest.clone());
    drop(state);
    progress(
        None,
        json!({"activity": latest, "activity_received_ns": now, "activity_available": true}),
    );
    Ok(())
}
