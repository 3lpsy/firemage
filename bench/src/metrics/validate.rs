use crate::error::{Failure, Outcome};
use serde_json::Value;

pub const PHASES: [&str; 8] = [
    "preparing",
    "scanning-source",
    "scanning-guest",
    "planning",
    "staging",
    "applying",
    "committing",
    "complete",
];
const COUNTERS: [&str; 7] = [
    "entries_scanned",
    "bytes_hashed",
    "bytes_staged",
    "bytes_transferred",
    "operations_completed",
    "elapsed_ms",
    "budget_remaining_ms",
];
const METRICS: [&str; 13] = [
    "throttle_ns",
    "transport_bytes",
    "recovery_bytes_verified",
    "staging_bytes_total",
    "staging_bytes_ready",
    "object_directory_flushes",
    "destination_batch_operations",
    "destination_batch_parent_flushes",
    "recovery_packs_created",
    "recovery_pack_members",
    "recovery_pack_file_flushes",
    "recovery_pack_evacuated_bytes",
    "recovery_store_bytes",
];

/// One activity payload: known counters as u64, a known phase and bounded metric names.
pub fn validate_activity(activity: &Value) -> Outcome<()> {
    let invalid = || Failure::failed("invalid activity counters or phase");
    let object = activity.as_object().ok_or_else(invalid)?;
    let known = |key: &str| {
        COUNTERS.contains(&key) || matches!(key, "phase" | "operations_total" | "metrics")
    };
    if object.keys().any(|key| !known(key))
        || !object
            .get("phase")
            .and_then(Value::as_str)
            .is_some_and(|phase| PHASES.contains(&phase))
        || !COUNTERS
            .iter()
            .all(|key| object.get(*key).is_some_and(Value::is_u64))
        || object
            .get("operations_total")
            .is_some_and(|total| !total.is_null() && !total.is_u64())
    {
        return Err(invalid());
    }
    let empty = serde_json::Map::new();
    let metrics = match object.get("metrics") {
        None => &empty,
        Some(value) => value
            .as_object()
            .ok_or_else(|| Failure::failed("invalid activity metrics"))?,
    };
    let metric_ok = |key: &str, value: &Value| match key {
        "phase_ns" => true,
        "first_durable_effect_ns" => value.is_null() || value.is_u64(),
        key if METRICS.contains(&key) => value.is_u64(),
        _ => false,
    };
    if metrics.iter().any(|(key, value)| !metric_ok(key, value)) {
        return Err(Failure::failed("invalid activity metrics"));
    }
    if let Some(phases) = metrics.get("phase_ns") {
        let valid = phases.as_object().is_some_and(|phases| {
            phases
                .iter()
                .all(|(key, value)| PHASES.contains(&key.as_str()) && value.is_u64())
        });
        if !valid {
            return Err(Failure::failed("invalid phase durations"));
        }
    }
    Ok(())
}
