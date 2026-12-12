use super::procfs::policy_expected;
use crate::error::{Failure, Outcome};
use crate::jsonio::is_keyed_by;
use serde_json::Value;
use std::collections::BTreeSet;

pub const SCHEMA: &str = "worker-memory-v1";
pub const SCOPE: &str = "per-writer sampled peaks with kernel memory high-water marks";
const COUNTERS: [&str; 5] = [
    "rss_bytes",
    "virtual_bytes",
    "threads",
    "kernel_peak_rss_bytes",
    "kernel_peak_virtual_bytes",
];
const WRITER: [&str; 9] = [
    "pid",
    "proc_starttime",
    "policy",
    "initial",
    "latest",
    "final",
    "peaks",
    "samples",
    "exited",
];

pub(super) fn invalid(message: &str) -> Failure {
    Failure::failed(message)
}

fn is_int(value: &Value) -> bool {
    value.is_i64() || value.is_u64()
}

fn is_valid_policy(policy: &Value) -> bool {
    let Some(object) = policy.as_object() else {
        return false;
    };
    let mut keys: Vec<&str> = policy_expected().iter().map(|(key, _)| *key).collect();
    keys.push("uid");
    is_keyed_by(object, &keys)
        && object["uid"].as_u64().is_some_and(|uid| uid != 0)
        && policy_expected()
            .iter()
            .all(|(key, value)| &object[*key] == value)
        && ["no_new_privs", "seccomp"]
            .iter()
            .all(|key| is_int(&object[*key]))
        && ["address_space_bytes", "open_files", "core_bytes"]
            .iter()
            .all(|key| {
                object[*key]
                    .as_array()
                    .is_some_and(|list| list.iter().all(is_int))
            })
}

fn is_valid_observation(observation: &Value, peaks: &Value) -> bool {
    let mut keys = COUNTERS.to_vec();
    keys.push("observed_monotonic_ns");
    observation.as_object().is_some_and(|object| {
        is_keyed_by(object, &keys)
            && object.values().all(Value::is_u64)
            && COUNTERS
                .iter()
                .all(|key| object[*key].as_u64() <= peaks[*key].as_u64())
    })
}

/// Worker memory evidence: at most two exactly confined writers, bounded reasons, and when complete
/// both writers' initial, final and exit evidence plus the first writer's three-helper thread increase.
pub fn validate_evidence(value: &Value, complete: bool) -> Outcome<()> {
    let object = value
        .as_object()
        .filter(|object| is_keyed_by(object, &["schema", "status", "writers", "reasons", "scope"]));
    let valid = object.is_some_and(|object| {
        object["schema"] == SCHEMA
            && matches!(
                object["status"].as_str(),
                Some("collecting" | "complete" | "incomplete")
            )
            && object["writers"]
                .as_array()
                .is_some_and(|writers| writers.len() <= 2)
            && object["reasons"].as_array().is_some_and(|reasons| {
                reasons.len() <= 8
                    && reasons.iter().all(|reason| {
                        reason
                            .as_str()
                            .is_some_and(|text| text.chars().count() <= 256)
                    })
            })
            && object["scope"] == SCOPE
    });
    if !valid {
        return Err(invalid("invalid worker memory evidence"));
    }
    let writers = value["writers"]
        .as_array()
        .ok_or_else(|| invalid("invalid worker memory writers"))?;
    let complete = complete || value["status"] == "complete";
    if complete
        && (value["status"] != "complete"
            || value["reasons"]
                .as_array()
                .is_some_and(|reasons| !reasons.is_empty())
            || writers.len() != 2)
    {
        return Err(invalid("worker memory evidence is incomplete"));
    }
    let mut identities = BTreeSet::new();
    for writer in writers {
        let identity = writer.as_object().filter(|object| {
            is_keyed_by(object, &WRITER)
                && ["pid", "proc_starttime", "samples"]
                    .iter()
                    .all(|key| object[*key].is_u64())
                && object["pid"] != 0
                && object["exited"].is_boolean()
        });
        if identity.is_none() {
            return Err(invalid("invalid worker identity evidence"));
        }
        if !identities.insert((writer["pid"].as_u64(), writer["proc_starttime"].as_u64())) {
            return Err(invalid("duplicate confined worker identity"));
        }
        let policy = &writer["policy"];
        if !policy.is_null() && !is_valid_policy(policy) {
            return Err(invalid("worker evidence has the wrong confinement policy"));
        }
        let peaks = &writer["peaks"];
        if !peaks.as_object().is_some_and(|object| {
            is_keyed_by(object, &COUNTERS) && object.values().all(Value::is_u64)
        }) {
            return Err(invalid("invalid worker memory peaks"));
        }
        let observations = [&writer["initial"], &writer["latest"], &writer["final"]];
        if observations
            .iter()
            .any(|observation| !observation.is_null() && !is_valid_observation(observation, peaks))
        {
            return Err(invalid("invalid worker memory checkpoint"));
        }
        if complete
            && (policy.is_null()
                || observations.iter().any(|observation| observation.is_null())
                || writer["exited"] != true
                || writer["samples"] == 0
                || writer["initial"]["observed_monotonic_ns"].as_u64()
                    > writer["final"]["observed_monotonic_ns"].as_u64())
        {
            return Err(invalid(
                "worker memory checkpoints or exit evidence are incomplete",
            ));
        }
    }
    if complete {
        let first = &writers[0];
        let (peak, initial) = (
            first["peaks"]["threads"].as_u64().unwrap_or(0),
            first["initial"]["threads"].as_u64().unwrap_or(0),
        );
        if peak < initial + 3 {
            return Err(invalid(
                "three-helper increase was not observed; concurrency evidence is incomplete",
            ));
        }
    }
    Ok(())
}
