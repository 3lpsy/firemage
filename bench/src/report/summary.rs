use crate::error::{Failure, Outcome};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

/// Median, p95 (nearest rank), extremes and sample stdev, as Python's `statistics` computed them.
pub fn distribution(values: &[u64]) -> Value {
    let mut values = values.to_vec();
    if values.is_empty() {
        return Value::Null;
    }
    values.sort_unstable();
    let count = values.len();
    let median = if count % 2 == 1 {
        json!(values[count / 2])
    } else {
        json!((values[count / 2 - 1] as f64 + values[count / 2] as f64) / 2.0)
    };
    let p95 = values[((count as f64 * 0.95).ceil() as usize).max(1) - 1];
    let stdev = (count > 1).then(|| {
        let mean = values.iter().map(|value| *value as f64).sum::<f64>() / count as f64;
        let variance = values
            .iter()
            .map(|value| (*value as f64 - mean).powi(2))
            .sum::<f64>()
            / (count - 1) as f64;
        variance.sqrt()
    });
    json!({"count": count, "median": median, "p95": p95, "minimum": values[0], "maximum": values[count - 1], "stdev": stdev})
}

fn duration(value: Option<&Value>) -> Outcome<u64> {
    value
        .and_then(Value::as_u64)
        .ok_or_else(|| Failure::failed("timing duration must be a nonnegative integer"))
}

fn indexed_walls(detail: &Value, indices: Option<&Value>) -> Outcome<Vec<u64>> {
    let samples = detail["samples"]
        .as_array()
        .ok_or_else(|| Failure::failed("timing report lacks samples"))?;
    let indices: Vec<u64> = indices
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(Value::as_u64)
        .collect::<Option<_>>()
        .unwrap_or_default();
    let mut unique = indices.clone();
    unique.sort_unstable();
    unique.dedup();
    if indices.is_empty()
        || unique.len() != indices.len()
        || indices.iter().any(|index| *index as usize >= samples.len())
    {
        return Err(Failure::failed(
            "timing phase requires distinct valid raw sample indices",
        ));
    }
    indices
        .iter()
        .map(|index| duration(samples[*index as usize].get("wall_ns")))
        .collect()
}

fn phase_wall(detail: &Value, phase: &Value) -> Outcome<u64> {
    let measured = indexed_walls(detail, phase.get("sample_indices"))?
        .iter()
        .sum();
    if duration(phase.get("sync_wall_ns"))? != measured {
        return Err(Failure::failed(
            "timing phase disagrees with its raw samples",
        ));
    }
    duration(phase.get("oracle_wall_ns"))?;
    Ok(measured)
}

/// The comparable wall times of one passed convergence-v1 record.
pub fn convergence_values(record: &Value) -> Outcome<Vec<u64>> {
    let detail = &record["result"];
    if detail["timing_schema"] != "convergence-v1" {
        return Err(Failure::failed("unknown benchmark timing schema"));
    }
    duration(detail.get("initial_sync_wall_ns"))?;
    phase_wall(detail, &detail["post_reopen_validation"])?;
    duration(detail["post_reopen_validation"].get("reopen_wall_ns"))?;
    let family = record["family"].as_str().unwrap_or_default();
    let case = record["case"].as_str().unwrap_or_default();
    if family == "idle" {
        return indexed_walls(detail, detail.get("idle_sample_indices"));
    }
    if case == "objects-warm" {
        return indexed_walls(detail, detail.get("warm_sample_indices"));
    }
    if family == "sharing" {
        let values: Vec<u64> = detail["samples"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|sample| sample.get("tiny_operation_ns"))
            .map(|value| duration(Some(value)))
            .collect::<Outcome<_>>()?;
        if values.is_empty() {
            return Err(Failure::failed(
                "sharing timing requires its tiny operation",
            ));
        }
        return Ok(values);
    }
    if family == "interactive" {
        let edits = detail["interactive_samples"]
            .as_array()
            .filter(|edits| !edits.is_empty())
            .ok_or_else(|| Failure::failed("interactive timing requires its edits"))?;
        return edits
            .iter()
            .map(|edit| phase_wall(detail, &edit["initial_convergence"]))
            .collect();
    }
    let phase = if family == "conflict" {
        "conflict_convergence"
    } else if family == "recovery" || matches!(case, "objects-revoke" | "objects-failed-completion")
    {
        "recovery_convergence"
    } else {
        "initial_convergence"
    };
    Ok(vec![phase_wall(detail, &detail[phase])?])
}

/// Per-case, per-revision distributions of passed, non-diagnostic, non-instrumented records.
pub fn summarize(records: &[Value]) -> Outcome<Value> {
    let mut grouped: BTreeMap<String, BTreeMap<String, Vec<u64>>> = BTreeMap::new();
    for record in records {
        let revision = record["revision"].as_str().unwrap_or_default();
        if record["status"] != "passed"
            || revision == "instrumented-candidate"
            || record.get("scope") == Some(&json!("diagnostic"))
        {
            continue;
        }
        let case = record["case"].as_str().unwrap_or_default().to_owned();
        let values = grouped
            .entry(case)
            .or_default()
            .entry(revision.to_owned())
            .or_default();
        let detail = &record["result"];
        if detail.get("timing_schema").is_some() {
            values.extend(convergence_values(record)?);
        } else if let Some(first) = detail["samples"]
            .get(0)
            .and_then(|sample| sample.get("wall_ns"))
            .and_then(Value::as_u64)
        {
            values.push(first);
        }
    }
    let summary: Map<String, Value> = grouped
        .into_iter()
        .map(|(case, revisions)| {
            (
                case,
                Value::Object(
                    revisions
                        .into_iter()
                        .map(|(revision, values)| (revision, distribution(&values)))
                        .collect(),
                ),
            )
        })
        .collect();
    Ok(Value::Object(summary))
}
