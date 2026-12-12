use super::probe::Session;
use crate::error::{Failure, Outcome};
use crate::report::{monotonic_ns, progress};
use serde_json::{Map, Value, json};
use std::io::Write;
use std::time::{Duration, Instant};

impl Session {
    /// Sends one command and waits for its reply; a `sync` also closes its telemetry window.
    pub fn request(
        &mut self,
        command: &str,
        arguments: Value,
        allow_error: bool,
        timeout: f64,
    ) -> Outcome<Map<String, Value>> {
        let request_deadline = Instant::now() + Duration::from_secs_f64(timeout.max(0.0));
        self.sequence += 1;
        let identity = self.sequence.to_string();
        let mut payload = arguments.as_object().cloned().unwrap_or_default();
        payload.insert("command".into(), json!(command));
        payload.insert("id".into(), json!(identity));
        let mut bytes = serde_json::to_vec(&payload)?;
        bytes.push(b'\n');
        if bytes.len() > 65536 {
            return Err(Failure::failed("oversized probe command"));
        }
        if command == "sync" {
            match &self.activity {
                Some(activity) => activity.begin(
                    &identity,
                    payload
                        .get("attachment")
                        .and_then(Value::as_u64)
                        .unwrap_or(0),
                ),
                None => progress(
                    None,
                    json!({"activity_available": false, "activity": null,
                    "activity_reason": "detailed probe telemetry not enabled"}),
                ),
            }
            progress(Some("sync"), json!({"request_id": identity}));
        }
        let started = monotonic_ns();
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| Failure::failed("probe input is closed"))?;
        stdin.write_all(&bytes)?;
        stdin.flush()?;
        let mut result = self.lines.next(Duration::from_secs_f64(timeout.max(0.0)))?;
        let received = monotonic_ns();
        if result.get("id") != Some(&json!(identity))
            || !result.get("ok").is_some_and(Value::is_boolean)
        {
            return Err(Failure::failed(
                "invalid probe response identity or outcome",
            ));
        }
        if result["ok"] == false && !allow_error {
            return Err(Failure::failed(
                result
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("probe operation failed"),
            ));
        }
        if command == "sync" && result["ok"] == true {
            self.observe_reply(
                &identity,
                result.get_mut("result").unwrap_or(&mut Value::Null),
                started,
                received,
                request_deadline,
            )?;
        }
        Ok(result)
    }

    fn observe_reply(
        &mut self,
        identity: &str,
        reply: &mut Value,
        started: u64,
        received: u64,
        deadline: Instant,
    ) -> Outcome<()> {
        let Some(activity) = &self.activity else {
            return Ok(());
        };
        let left = || {
            deadline
                .saturating_duration_since(Instant::now())
                .as_secs_f64()
        };
        if self.batch.is_some() {
            reply["request_wall_ns"] = json!(received - started);
            reply["observer_wait_ns"] = json!(0);
            reply["batch_checkpoint"] = Value::Null;
        }
        let observed = activity.finish(reply.get("live_activity"), left());
        let outcome = observed.map(|observation| {
            reply["activity_observation"] = observation;
            if let Some(batch) = &self.batch {
                reply["batch_checkpoint"] = json!(batch.checkpoint(identity, received, left()));
            }
        });
        if let Some(batch) = &self.batch {
            reply["observer_wait_ns"] = json!(monotonic_ns() - received);
            if let Err(error) = outcome {
                batch.fail("terminal observation interrupted after reply");
                return Err(error.with_sample(reply.clone()));
            }
        }
        outcome
    }
}
