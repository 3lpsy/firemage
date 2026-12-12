use crate::error::{Failure, Outcome};
use crate::jsonio::encoded;
use crate::report::{
    BATCH_LIMIT, BATCH_SCHEMA, batch_counters, monotonic_ns, validate_batch_observation,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub(super) type Owner = (u64, u64, String);

/// The shared state behind one `BatchTiming`, mutated under its lock.
#[derive(Default)]
pub(super) struct Inner {
    pub(super) coordinator_pid: u64,
    pub(super) owned: BTreeMap<Owner, Value>,
    pub(super) streams: BTreeMap<String, Value>,
    pub(super) by_owner: BTreeMap<Owner, String>,
    pub(super) pending: BTreeMap<Owner, Value>,
    pub(super) checkpoints: Vec<Value>,
    pub(super) reasons: Vec<String>,
    pub(super) binding: bool,
    pub(super) retained_bytes: usize,
}

fn size(value: &Value) -> usize {
    if value.is_null() {
        0
    } else {
        encoded(value).len()
    }
}

pub(super) fn owner_of(value: &Value) -> Owner {
    (
        value["pid"].as_u64().unwrap_or_default(),
        value["proc_starttime"].as_u64().unwrap_or_default(),
        value["role"].as_str().unwrap_or_default().to_owned(),
    )
}

impl Inner {
    pub(super) fn fail(&mut self, reason: &str) -> bool {
        let reason: String = reason.chars().take(256).collect();
        if !self.reasons.contains(&reason) && self.reasons.len() < 8 {
            self.reasons.push(reason);
            return true;
        }
        false
    }

    pub(super) fn reserve(&mut self, before: &Value, after: &Value, records: usize) -> bool {
        let change =
            size(after) as isize - size(before) as isize + if before.is_null() { 64 } else { 0 };
        let bytes = self.retained_bytes as isize + change;
        if bytes > (BATCH_LIMIT - 4096) as isize
            || self.streams.len() * 3 + self.checkpoints.len() + records > 2048
        {
            self.fail("batch evidence retention bound reached");
            return false;
        }
        self.retained_bytes = bytes.max(0) as usize;
        true
    }

    pub(super) fn live(&self, status: Option<&str>) -> Value {
        let processes: Vec<&Value> = self
            .owned
            .keys()
            .filter_map(|key| self.by_owner.get(key))
            .map(|instance| &self.streams[instance]["latest"])
            .collect();
        let status = status.unwrap_or(if self.reasons.is_empty() {
            "collecting"
        } else {
            "incomplete"
        });
        json!({"schema": BATCH_SCHEMA, "status": status, "processes": processes, "reasons": self.reasons})
    }

    pub(super) fn accept(&mut self, value: &Value) -> Outcome<()> {
        validate_batch_observation(value, Some(monotonic_ns()))?;
        let key = owner_of(value);
        if !self.owned.contains_key(&key) {
            let retired = self
                .by_owner
                .get(&key)
                .and_then(|instance| self.streams.get(instance))
                .filter(|stream| stream["retired"] == true);
            if let Some(stream) = retired {
                let final_ = &stream["final"];
                if final_.is_null()
                    || value["instance"] != final_["instance"]
                    || !value["error"].is_null()
                    || value["snapshot"] != final_["snapshot"]
                {
                    return Err(Failure::failed(
                        "retired process changed after its terminal boundary",
                    ));
                }
                return Ok(());
            }
            if self.binding {
                if !self.pending.contains_key(&key) && self.pending.len() >= 16 {
                    self.fail("pre-identity timing buffer exhausted");
                } else {
                    self.pending.insert(key, value.clone());
                }
                return Ok(());
            }
            return Err(Failure::failed("timing process is not an owned identity"));
        }
        let instance = value["instance"].as_str().unwrap_or_default().to_owned();
        if self
            .by_owner
            .get(&key)
            .is_some_and(|prior| *prior != instance)
        {
            return Err(Failure::failed(
                "timing instance changed within the same process",
            ));
        }
        let stream = self.streams.get(&instance).cloned();
        if stream
            .as_ref()
            .is_some_and(|stream| stream["owned"] != self.owned[&key])
        {
            return Err(Failure::failed(
                "timing instance reused by a different process",
            ));
        }
        let previous = stream
            .as_ref()
            .map(|stream| &stream["latest"])
            .filter(|latest| !latest.is_null());
        if let Some(previous) = previous {
            if value["sequence"].as_u64() <= previous["sequence"].as_u64()
                || value["snapshot_start_ns"].as_u64() < previous["snapshot_start_ns"].as_u64()
                || value["dropped"].as_u64() < previous["dropped"].as_u64()
            {
                return Err(Failure::failed("regressing process timing observation"));
            }
            let (before, after) = (&previous["snapshot"], &value["snapshot"]);
            if !before.is_null() && !after.is_null() {
                if before["schema"] != after["schema"] {
                    return Err(Failure::failed(
                        "batch snapshot schema changed within a process",
                    ));
                }
                if batch_counters(before)
                    .iter()
                    .zip(batch_counters(after))
                    .any(|(old, new)| new < *old)
                {
                    return Err(Failure::failed("regressing cumulative batch counters"));
                }
            }
        }
        let mut updated = stream.clone().unwrap_or_else(
            || json!({"owned": self.owned[&key], "initial": null, "final": null, "retired": false}),
        );
        updated["latest"] = value.clone();
        let snapshot = &value["snapshot"];
        if snapshot.is_null() || snapshot["saturated"] == true {
            self.fail(
                value["error"]
                    .as_str()
                    .unwrap_or("batch timing counter saturation"),
            );
        } else if stream.is_none() {
            let busy = batch_counters(snapshot).iter().any(|counter| *counter != 0)
                || snapshot["active_batches"] != 0;
            if busy {
                self.fail("timing process lacks a zero-work initial snapshot");
            } else {
                updated["initial"] = value.clone();
            }
        }
        if self.reserve(
            stream.as_ref().unwrap_or(&Value::Null),
            &updated,
            if stream.is_none() { 3 } else { 0 },
        ) {
            self.streams.insert(instance.clone(), updated);
            self.by_owner.insert(key, instance);
        }
        Ok(())
    }
}
