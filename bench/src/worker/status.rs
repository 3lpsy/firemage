use super::validate::{invalid, validate_evidence};
use crate::error::Outcome;
use crate::jsonio::is_keyed_by;
use crate::metrics::PHASES;
use serde_json::Value;

/// One published worker status observation and its optional active phase.
pub fn validate_status(value: &Value, now: Option<u64>) -> Outcome<()> {
    let keys = [
        "schema",
        "scope",
        "attachment",
        "operation_id",
        "sequence",
        "observed_monotonic_ns",
        "state",
        "revision",
        "active_attachment",
        "activity",
        "error",
    ];
    let valid = value.as_object().is_some_and(|object| {
        is_keyed_by(object, &keys)
            && object["schema"].as_u64() == Some(1)
            && object["scope"] == "current-worker-status"
            && object["attachment"] == "guest-0"
            && (object["active_attachment"].is_null() || object["active_attachment"] == "guest-0")
            && object["operation_id"]
                .as_str()
                .is_some_and(|id| (1..=128).contains(&id.chars().count()))
            && ["sequence", "observed_monotonic_ns", "revision"]
                .iter()
                .all(|key| object[*key].is_u64())
            && object["sequence"] != 0
            && now.is_none_or(|now| object["observed_monotonic_ns"].as_u64() <= Some(now))
            && matches!(
                object["state"].as_str(),
                Some("initial-active" | "live" | "retrying" | "disconnected" | "failed")
            )
            && (object["error"].is_null()
                || object["error"]
                    .as_str()
                    .is_some_and(|text| text.chars().count() <= 512))
    });
    if !valid {
        return Err(invalid("invalid worker status observation"));
    }
    let activity = &value["activity"];
    if activity.is_null() {
        return Ok(());
    }
    let phase = activity.get("phase").and_then(Value::as_str);
    let Some(object) = activity.as_object().filter(|_| {
        phase.is_some_and(|phase| PHASES.contains(&phase))
            && value["active_attachment"] == "guest-0"
    }) else {
        return Err(invalid("invalid active worker phase"));
    };
    let counter_ok = |key: &str, number: &Value| {
        matches!(key, "phase" | "metrics")
            || (key == "operations_total" && number.is_null())
            || number.is_u64()
    };
    if object.iter().any(|(key, number)| !counter_ok(key, number)) {
        return Err(invalid("invalid active worker counter"));
    }
    let empty = serde_json::Map::new();
    let metrics = match object.get("metrics") {
        None => &empty,
        Some(metrics) => metrics
            .as_object()
            .ok_or_else(|| invalid("invalid worker metrics"))?,
    };
    for (key, number) in metrics {
        if key == "phase_ns" {
            let phases = number.as_object().is_some_and(|phases| {
                phases
                    .iter()
                    .all(|(name, value)| PHASES.contains(&name.as_str()) && value.is_u64())
            });
            if !phases {
                return Err(invalid("invalid worker phase durations"));
            }
        } else if !(key == "first_durable_effect_ns" && number.is_null()) && !number.is_u64() {
            return Err(invalid("invalid worker metric"));
        }
    }
    Ok(())
}

/// The worker diagnostic's retained result: the full SDK, the strict oracle, both typed outcomes and sampling.
pub fn validate_result(detail: &Value) -> Outcome<()> {
    let full = detail.is_object()
        && detail["timing_schema"] == "convergence-v1"
        && detail["oracle_status"] == "passed"
        && detail["entries"] == 81600
        && detail["payload_bytes"] == 81_920_000
        && detail["session_setup_ns"].is_u64();
    if !full {
        return Err(invalid(
            "worker diagnostic omitted the full SDK or strict oracle",
        ));
    }
    validate_evidence(detail.get("worker_memory").unwrap_or(&Value::Null), true)?;
    let samples = detail["samples"]
        .as_array()
        .filter(|samples| samples.len() == 2)
        .ok_or_else(|| {
            invalid("worker diagnostic requires initial and reopened synchronization samples")
        })?;
    for (index, name) in ["initial_convergence", "post_reopen_validation"]
        .into_iter()
        .enumerate()
    {
        let (sample, phase) = (&samples[index], &detail[name]);
        let timed = sample.is_object()
            && sample["wall_ns"].is_u64()
            && phase.is_object()
            && phase["sample_indices"] == serde_json::json!([index])
            && phase["sync_wall_ns"] == sample["wall_ns"]
            && ["sync_wall_ns", "oracle_wall_ns", "total_wall_ns"]
                .iter()
                .all(|key| phase[*key].is_u64())
            && phase["total_wall_ns"].as_u64()
                >= phase["sync_wall_ns"]
                    .as_u64()
                    .zip(phase["oracle_wall_ns"].as_u64())
                    .map(|(sync, oracle)| sync + oracle);
        if !timed {
            return Err(invalid(
                "worker diagnostic has incomplete convergence timings",
            ));
        }
        let state = |outcome: &Value| outcome.pointer("/result/worker_result/state").cloned();
        let resumed = sample.get("resumed_passes").and_then(Value::as_array);
        let typed = sample["probe"]["ok"] == true
            && state(&sample["probe"]) == Some("committed".into())
            && resumed.is_some_and(|passes| {
                passes.len() <= 63
                    && passes
                        .iter()
                        .all(|pass| state(pass) == Some("yielded".into()))
            });
        if !typed {
            return Err(invalid(
                "worker diagnostic did not retain successful typed operation outcomes",
            ));
        }
    }
    let processes = &detail["processes"];
    let sampled = detail["initial_sync_wall_ns"] == samples[0]["wall_ns"]
        && detail["post_reopen_validation"]["reopen_wall_ns"].is_u64()
        && processes.is_object()
        && processes["error"].is_null()
        && processes["samples"].as_u64().is_some_and(|count| count > 0);
    if !sampled {
        return Err(invalid(
            "worker diagnostic lacks valid reopen or process sampling evidence",
        ));
    }
    Ok(())
}
