use super::live::validate_batch_live;
use super::observation::{BATCH_LIMIT, BATCH_SCHEMA, batch_counters, validate_batch_observation};
use crate::error::{Failure, Outcome};
use crate::jsonio::{encoded, is_keyed_by, is_unsigned};
use serde_json::{Value, json};
use std::collections::BTreeSet;

fn invalid(message: &str) -> Failure {
    Failure::failed(message)
}

fn expected_roles(mode: &str) -> Vec<&'static str> {
    if mode == "protocol" {
        vec!["coordinator", "endpoint"]
    } else {
        vec!["coordinator"]
    }
}

/// The retained per-process attribution: identities, monotonic snapshots and fresh checkpoints.
pub fn validate_batch_evidence(value: &Value, mode: &str, require_complete: bool) -> Outcome<()> {
    let keys = [
        "schema",
        "status",
        "reasons",
        "mode",
        "coordinator_pid",
        "instances",
        "checkpoints",
    ];
    let object = value
        .as_object()
        .filter(|object| is_keyed_by(object, &keys))
        .ok_or_else(|| invalid("invalid retained batch attribution"))?;
    let instances = object["instances"]
        .as_object()
        .ok_or_else(|| invalid("invalid batch instances"))?;
    let checkpoints = object["checkpoints"]
        .as_array()
        .ok_or_else(|| invalid("invalid batch checkpoints"))?;
    if object["schema"] != BATCH_SCHEMA
        || object["mode"] != mode
        || !matches!(mode, "local" | "protocol")
        || !matches!(object["status"].as_str(), Some("complete" | "incomplete"))
        || !is_unsigned(object.get("coordinator_pid"))
        || instances.len() * 3 + checkpoints.len() > 2048
        || encoded(value).len() > BATCH_LIMIT
    {
        return Err(invalid("invalid retained batch attribution"));
    }
    validate_batch_live(
        &json!({"schema": BATCH_SCHEMA, "status": object["status"], "processes": [], "reasons": object["reasons"]}),
        None,
    )?;
    let complete = object["status"] == "complete";
    let reasons_empty = object["reasons"].as_array().is_some_and(Vec::is_empty);
    if (require_complete && !complete) || (complete && (!reasons_empty || checkpoints.is_empty())) {
        return Err(invalid("batch attribution is incomplete"));
    }
    let mut owners = BTreeSet::new();
    for (instance, stream) in instances {
        validate_stream(
            instance,
            stream,
            complete,
            &mut owners,
            object["coordinator_pid"].as_u64(),
        )?;
    }
    let mut seen = BTreeSet::new();
    let mut requests = BTreeSet::new();
    for checkpoint in checkpoints {
        let valid = checkpoint.as_object().is_some_and(|object| {
            is_keyed_by(object, &["request_id", "reply_received_ns", "observations"])
                && object["request_id"]
                    .as_str()
                    .is_some_and(|id| (1..=64).contains(&id.chars().count()))
                && object["reply_received_ns"].is_u64()
        });
        if !valid {
            return Err(invalid("invalid batch checkpoint"));
        }
        if !requests.insert(
            checkpoint["request_id"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
        ) {
            return Err(invalid("duplicate batch request checkpoint"));
        }
        let mut roles = Vec::new();
        for qualified in checkpoint["observations"]
            .as_array()
            .ok_or_else(|| invalid("invalid batch observations"))?
        {
            let fields = [
                "instance",
                "sequence",
                "snapshot_start_ns",
                "started_batches",
                "finished_batches",
                "active_batches",
            ];
            let Some(entry) = qualified
                .as_object()
                .filter(|entry| is_keyed_by(entry, &fields))
            else {
                return Err(invalid("invalid qualified batch checkpoint"));
            };
            let name = entry["instance"].as_str().unwrap_or_default();
            if !instances.contains_key(name)
                || entry
                    .iter()
                    .any(|(key, number)| key != "instance" && !number.is_u64())
            {
                return Err(invalid("invalid qualified batch checkpoint"));
            }
            let stream = &instances[name];
            let get = |key: &str| entry[key].as_u64().unwrap_or_default();
            let (initial, final_) = (&stream["initial"], &stream["final"]);
            let stale = get("active_batches") != 0
                || get("started_batches") != get("finished_batches")
                || get("snapshot_start_ns")
                    < checkpoint["reply_received_ns"].as_u64().unwrap_or_default()
                || get("sequence") == 0
                || (!initial.is_null()
                    && (get("sequence") < initial["sequence"].as_u64().unwrap_or_default()
                        || get("snapshot_start_ns")
                            < initial["snapshot_start_ns"].as_u64().unwrap_or_default()))
                || final_.is_null()
                || get("sequence") > final_["sequence"].as_u64().unwrap_or_default()
                || get("snapshot_start_ns")
                    > final_["snapshot_start_ns"].as_u64().unwrap_or_default()
                || final_["snapshot"].is_null()
                || get("finished_batches")
                    > final_["snapshot"]["finished_batches"]
                        .as_u64()
                        .unwrap_or_default();
            if stale {
                return Err(invalid(
                    "batch checkpoint lacks fresh retained terminal evidence",
                ));
            }
            roles.push(stream["owned"]["role"].as_str().unwrap_or_default());
            seen.insert(name.to_owned());
        }
        roles.sort_unstable();
        if complete && roles != expected_roles(mode) {
            return Err(invalid("batch checkpoint omitted an owned process"));
        }
    }
    if complete && seen.len() != instances.len() {
        return Err(invalid("batch process has no completed checkpoint"));
    }
    Ok(())
}

fn validate_stream(
    instance: &str,
    stream: &Value,
    complete: bool,
    owners: &mut BTreeSet<(u64, u64, String)>,
    coordinator: Option<u64>,
) -> Outcome<()> {
    let stream = stream
        .as_object()
        .filter(|object| {
            is_keyed_by(object, &["owned", "initial", "latest", "final", "retired"])
                && object["retired"].is_boolean()
        })
        .ok_or_else(|| invalid("invalid batch process evidence"))?;
    let owned = stream["owned"]
        .as_object()
        .filter(|object| is_keyed_by(object, &["pid", "proc_starttime", "role", "attachment"]))
        .ok_or_else(|| invalid("invalid batch ownership evidence"))?;
    let role = owned["role"].as_str().unwrap_or_default();
    if !owned["pid"].is_u64()
        || !owned["proc_starttime"].is_u64()
        || !matches!(role, "coordinator" | "endpoint")
        || (role == "coordinator" && !owned["attachment"].is_null())
        || (role == "endpoint" && owned["attachment"].as_u64() != Some(0))
    {
        return Err(invalid("invalid batch ownership identity"));
    }
    let owner = (
        owned["pid"].as_u64().unwrap_or_default(),
        owned["proc_starttime"].as_u64().unwrap_or_default(),
        role.to_owned(),
    );
    if !owners.insert(owner) {
        return Err(invalid("batch process has multiple timing instances"));
    }
    for name in ["initial", "latest", "final"] {
        let observation = &stream[name];
        if observation.is_null() {
            if complete {
                return Err(invalid("batch process lacks initial or final evidence"));
            }
            continue;
        }
        validate_batch_observation(observation, None)?;
        if observation["instance"] != instance
            || owned
                .iter()
                .any(|(key, number)| &observation[key] != number)
        {
            return Err(invalid("batch process differs from owned identity"));
        }
        let snapshot = &observation["snapshot"];
        if complete && (!observation["error"].is_null() || snapshot["saturated"] == true) {
            return Err(invalid("batch process has poisoned or saturated evidence"));
        }
        if complete
            && name == "initial"
            && (batch_counters(snapshot).iter().any(|value| *value != 0)
                || snapshot["active_batches"] != 0)
        {
            return Err(invalid("batch initial snapshot is not zero work"));
        }
        if complete && name == "final" && snapshot["active_batches"] != 0 {
            return Err(invalid("batch final snapshot still has active work"));
        }
    }
    if complete {
        let (initial, final_, latest) = (&stream["initial"], &stream["final"], &stream["latest"]);
        let ordered = |key: &str| {
            initial[key].as_u64() <= final_[key].as_u64()
                && final_[key].as_u64() <= latest[key].as_u64()
        };
        let schemas = initial["snapshot"]["schema"] == final_["snapshot"]["schema"]
            && final_["snapshot"]["schema"] == latest["snapshot"]["schema"];
        let regress = batch_counters(&final_["snapshot"])
            .iter()
            .zip(batch_counters(&latest["snapshot"]))
            .any(|(before, after)| *before > after);
        if !schemas || !ordered("sequence") || !ordered("snapshot_start_ns") || regress {
            return Err(invalid("retained batch snapshots regress"));
        }
    }
    if role == "coordinator" && owned["pid"].as_u64() != coordinator {
        return Err(invalid("batch coordinator differs from launched process"));
    }
    Ok(())
}
