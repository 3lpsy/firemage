use crate::error::{Failure, Outcome};
use crate::jsonio::{is_keyed_by, is_unsigned};
use serde_json::{Map, Value};

pub const BATCH_SCHEMA: &str = "batch-attribution-v1";
pub const BATCH_LIMIT: usize = 2 * 1024 * 1024;
const PHASES: [&str; 8] = [
    "error_parent_ns",
    "fallback_ns",
    "flush_ns",
    "parent_finish_ns",
    "prepare_ns",
    "preflight_ns",
    "publish_ns",
    "reserve_ns",
];
const COUNTS: [&str; 8] = [
    "active_batches",
    "batch_wall_ns",
    "finished_batches",
    "prepared_batches",
    "returned_success_batches",
    "single_slot_batches",
    "started_batches",
    "unattributed_wall_ns",
];
const FLUSHES: [&str; 4] = ["calls", "returned_errors", "unwinds", "wall_ns_sum"];
const ADMISSIONS: [&str; 4] = ["busy", "concurrent", "one_file", "spawn_failed"];

fn invalid(message: &str) -> Failure {
    Failure::failed(message)
}

// Wide enough that sums of u64 counters cannot wrap, as Python integers never did.
fn number(object: &Map<String, Value>, key: &str) -> u128 {
    object
        .get(key)
        .and_then(Value::as_u64)
        .map_or(0, u128::from)
}

fn part_sum(snapshot: &Map<String, Value>, key: &str) -> u128 {
    snapshot[key]
        .as_object()
        .map(|part| {
            part.values()
                .filter_map(Value::as_u64)
                .map(u128::from)
                .sum()
        })
        .unwrap_or_default()
}

/// One process's batch-timing datagram: identity, clock order and internally consistent totals.
pub fn validate_batch_observation(value: &Value, now: Option<u64>) -> Outcome<()> {
    let keys = [
        "schema",
        "type",
        "role",
        "pid",
        "proc_starttime",
        "instance",
        "attachment",
        "sequence",
        "snapshot_start_ns",
        "dropped",
        "snapshot",
        "error",
    ];
    let object = value
        .as_object()
        .filter(|object| is_keyed_by(object, &keys))
        .ok_or_else(|| invalid("invalid batch timing identity or clock"))?;
    let role = object["role"].as_str().unwrap_or_default();
    if object["schema"].as_u64() != Some(1)
        || object["type"] != "batch-timing"
        || !matches!(role, "coordinator" | "endpoint")
        || ![
            "pid",
            "proc_starttime",
            "sequence",
            "snapshot_start_ns",
            "dropped",
        ]
        .iter()
        .all(|key| is_unsigned(object.get(*key)))
        || number(object, "pid") == 0
        || number(object, "sequence") == 0
        || number(object, "dropped") >= number(object, "sequence")
        || !object["instance"].is_string()
        || now.is_some_and(|now| number(object, "snapshot_start_ns") > u128::from(now))
    {
        return Err(invalid("invalid batch timing identity or clock"));
    }
    let instance = object["instance"].as_str().unwrap_or_default();
    match uuid::Uuid::parse_str(instance) {
        Ok(parsed)
            if parsed.hyphenated().to_string() == instance
                && parsed.get_version_num() == 4
                && parsed.get_variant() == uuid::Variant::RFC4122 => {}
        _ => return Err(invalid("invalid batch timing instance")),
    }
    let attachment = &object["attachment"];
    if (role == "coordinator" && !attachment.is_null())
        || (role == "endpoint" && attachment.as_u64() != Some(0))
    {
        return Err(invalid("batch timing attachment differs from its role"));
    }
    let (snapshot, error) = (&object["snapshot"], &object["error"]);
    if !error.is_null() {
        let text = error.as_str().unwrap_or_default();
        if !snapshot.is_null()
            || !error.is_string()
            || text.is_empty()
            || text.chars().count() > 512
        {
            return Err(invalid("invalid batch timing error"));
        }
        return Ok(());
    }
    validate_snapshot(snapshot)
}

fn validate_snapshot(snapshot: &Value) -> Outcome<()> {
    let snapshot = snapshot
        .as_object()
        .ok_or_else(|| invalid("invalid batch timing snapshot"))?;
    let schema = snapshot.get("schema").and_then(Value::as_u64);
    let mut expected: Vec<&str> = COUNTS.to_vec();
    expected.extend([
        "schema",
        "phases",
        "file_flushes",
        "admissions",
        "declared_batch_sizes",
        "saturated",
    ]);
    if schema == Some(2) {
        expected.push("admitted_lanes");
    }
    if !is_keyed_by(snapshot, &expected)
        || !matches!(schema, Some(1 | 2))
        || !snapshot["saturated"].is_boolean()
        || !COUNTS.iter().all(|key| is_unsigned(snapshot.get(*key)))
    {
        return Err(invalid("invalid batch timing snapshot"));
    }
    for (name, fields) in [
        ("phases", &PHASES[..]),
        ("file_flushes", &FLUSHES[..]),
        ("admissions", &ADMISSIONS[..]),
    ] {
        let part = snapshot[name].as_object();
        if !part.is_some_and(|part| {
            is_keyed_by(part, fields) && part.values().all(|value| value.is_u64())
        }) {
            return Err(invalid(&format!("invalid batch timing {name}")));
        }
    }
    let sizes = snapshot["declared_batch_sizes"].as_array();
    if !sizes.is_some_and(|sizes| sizes.len() == 32 && sizes.iter().all(Value::is_u64)) {
        return Err(invalid("invalid batch size histogram"));
    }
    let saturated = snapshot["saturated"] == true;
    let admissions = part_sum(snapshot, "admissions");
    if schema == Some(2) {
        let lanes = snapshot["admitted_lanes"].as_array();
        if !lanes.is_some_and(|lanes| lanes.len() == 4 && lanes.iter().all(Value::is_u64)) {
            return Err(invalid("invalid admitted lane histogram"));
        }
        let total: u128 = lanes
            .into_iter()
            .flatten()
            .filter_map(Value::as_u64)
            .map(u128::from)
            .sum();
        if !saturated && total != admissions {
            return Err(invalid("inconsistent admitted lane totals"));
        }
    }
    let size_total: u128 = sizes
        .into_iter()
        .flatten()
        .filter_map(Value::as_u64)
        .map(u128::from)
        .sum();
    let flushes = snapshot["file_flushes"]
        .as_object()
        .ok_or_else(|| invalid("invalid batch file flushes"))?;
    let get = |key: &str| number(snapshot, key);
    if !saturated
        && (get("started_batches").checked_sub(get("finished_batches"))
            != Some(get("active_batches"))
            || size_total != get("started_batches")
            || part_sum(snapshot, "phases") + get("unattributed_wall_ns") != get("batch_wall_ns")
            || get("returned_success_batches") > get("finished_batches")
            || get("prepared_batches") + get("single_slot_batches") > get("finished_batches")
            || admissions > get("prepared_batches")
            || number(flushes, "returned_errors") + number(flushes, "unwinds")
                > number(flushes, "calls"))
    {
        return Err(invalid("inconsistent batch timing totals"));
    }
    Ok(())
}

/// Every cumulative counter in a fixed order, for monotonicity checks; active work is excluded.
pub fn batch_counters(snapshot: &Value) -> Vec<u64> {
    let mut counters: Vec<u64> = COUNTS
        .iter()
        .filter(|key| **key != "active_batches")
        .map(|key| snapshot[*key].as_u64().unwrap_or_default())
        .collect();
    for part in ["phases", "file_flushes", "admissions"] {
        if let Some(part) = snapshot[part].as_object() {
            counters.extend(part.values().filter_map(Value::as_u64));
        }
    }
    for list in ["declared_batch_sizes", "admitted_lanes"] {
        counters.extend(
            snapshot
                .get(list)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_u64),
        );
    }
    counters
}
