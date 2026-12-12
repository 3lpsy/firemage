use super::binding::BatchTiming;
use crate::report::{BATCH_SCHEMA, progress, validate_batch_evidence};
use serde_json::{Value, json};
use std::thread;
use std::time::{Duration, Instant};

impl BatchTiming {
    /// Waits up to three seconds for every owned process's zero-work initial snapshot.
    pub fn wait_initial(&self, timeout: f64) {
        let deadline = Instant::now() + Duration::from_secs_f64(timeout.clamp(0.0, 3.0));
        loop {
            {
                let inner = self.lock();
                let ready = !inner.owned.is_empty()
                    && inner.owned.keys().all(|key| {
                        inner
                            .by_owner
                            .get(key)
                            .is_some_and(|instance| !inner.streams[instance]["initial"].is_null())
                    });
                if ready {
                    return;
                }
            }
            if Instant::now() >= deadline {
                self.fail("initial batch timing evidence unavailable");
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    /// Retains each owned process's first zero-active snapshot taken after the sync reply.
    pub fn checkpoint(&self, request: &str, reply_ns: u64, timeout: f64) -> Option<usize> {
        let deadline = Instant::now() + Duration::from_secs_f64(timeout.clamp(0.0, 3.0));
        let observations = loop {
            let observations: Vec<Value> = {
                let inner = self.lock();
                inner
                    .owned
                    .keys()
                    .filter_map(|key| inner.by_owner.get(key))
                    .map(|instance| inner.streams[instance]["latest"].clone())
                    .filter(|latest| {
                        latest["snapshot_start_ns"].as_u64() >= Some(reply_ns)
                            && !latest["snapshot"].is_null()
                            && latest["snapshot"]["saturated"] == false
                            && latest["snapshot"]["active_batches"] == 0
                    })
                    .collect()
            };
            let owned = self.lock().owned.len();
            if owned > 0 && observations.len() == owned {
                break observations;
            }
            if Instant::now() >= deadline {
                self.fail(&format!(
                    "fresh zero-active post-reply timing unavailable for {request}"
                ));
                break observations;
            }
            thread::sleep(Duration::from_millis(10));
        };
        let mut inner = self.lock();
        let mut qualified = Vec::new();
        for observation in observations {
            let instance = observation["instance"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            let stream = inner.streams[&instance].clone();
            let mut updated = stream.clone();
            updated["final"] = observation.clone();
            if inner.reserve(&stream, &updated, 0) {
                inner.streams.insert(instance.clone(), updated);
                let snapshot = &observation["snapshot"];
                qualified.push(json!({"instance": instance, "sequence": observation["sequence"], "snapshot_start_ns": observation["snapshot_start_ns"],
                    "started_batches": snapshot["started_batches"], "finished_batches": snapshot["finished_batches"], "active_batches": snapshot["active_batches"]}));
            }
        }
        let checkpoint = json!({"request_id": request, "reply_received_ns": reply_ns, "observations": qualified});
        if inner.reserve(&Value::Null, &checkpoint, 1) {
            inner.checkpoints.push(checkpoint);
            return Some(inner.checkpoints.len() - 1);
        }
        None
    }

    /// The retained evidence, validated; any validation failure marks it incomplete.
    pub fn evidence(&self) -> Value {
        let mut inner = self.lock();
        if inner.checkpoints.is_empty()
            || inner
                .streams
                .values()
                .any(|stream| stream["initial"].is_null() || stream["final"].is_null())
        {
            inner.fail("initial or terminal process evidence missing");
        }
        let status = if inner.reasons.is_empty() {
            "complete"
        } else {
            "incomplete"
        };
        let mut value = json!({"schema": BATCH_SCHEMA, "status": status, "reasons": inner.reasons, "mode": self.mode,
            "coordinator_pid": inner.coordinator_pid, "instances": inner.streams, "checkpoints": inner.checkpoints});
        if let Err(error) = validate_batch_evidence(&value, &self.mode, false) {
            inner.fail(&error.message);
            value["status"] = json!("incomplete");
            value["reasons"] = json!(inner.reasons);
        }
        let status = value["status"].as_str().map(str::to_owned);
        progress(None, json!({"batch_timing": inner.live(status.as_deref())}));
        value
    }
}
