use super::measured::state_of;
use super::probe::Session;
use crate::control::{ensure_running, remaining};
use crate::error::{Failure, Outcome};
use serde_json::{Value, json};
use std::thread;
use std::time::{Duration, Instant};

impl Session {
    /// Admits an asynchronous sync and returns its operation id.
    pub fn start(
        &mut self,
        attachment: u64,
        timeout_ms: u64,
        read_timeout: Option<f64>,
    ) -> Outcome<String> {
        ensure_running()?;
        let timeout_ms = timeout_ms.min(300_000);
        let read = read_timeout.unwrap_or(timeout_ms as f64 / 1000.0);
        let reply = self.request(
            "start",
            json!({"attachment": attachment, "timeout_ms": timeout_ms}),
            false,
            read,
        )?;
        let operation = reply["result"]["operation_id"]
            .as_str()
            .ok_or_else(|| Failure::failed("invalid operation identity"))?
            .to_owned();
        self.operations.insert(operation.clone(), attachment);
        Ok(operation)
    }

    /// Polls an operation to completion, restarting it when the worker yields.
    pub fn wait(&mut self, operation: &str, timeout: f64) -> Outcome<Value> {
        let deadline = Instant::now() + Duration::from_secs_f64(timeout);
        let attachment = self.operations[operation];
        let mut operation = operation.to_owned();
        let mut passes = Vec::new();
        while Instant::now() < deadline {
            ensure_running()?;
            let value = self.request(
                "poll",
                json!({"operation_id": operation}),
                false,
                remaining(deadline)?,
            )?;
            if value["result"]["done"] == true {
                let outcome = value["result"]["outcome"].clone();
                self.request(
                    "acknowledge",
                    json!({"operation_id": operation}),
                    false,
                    remaining(deadline)?,
                )?;
                self.operations.remove(&operation);
                passes.push(outcome.clone());
                if state_of(&outcome) == Some("yielded") {
                    let left = remaining(deadline)?;
                    operation =
                        self.start(attachment, ((left * 1000.0) as u64).max(1), Some(left))?;
                    continue;
                }
                if outcome["ok"] != true {
                    return Err(Failure::failed(
                        outcome["error"]
                            .as_str()
                            .unwrap_or("asynchronous synchronization failed"),
                    ));
                }
                return Ok(
                    json!({"outcome": outcome, "yielded_passes": passes[..passes.len() - 1]}),
                );
            }
            thread::sleep(Duration::from_secs_f64(remaining(deadline)?.min(0.02)));
        }
        Err(Failure::timeout("asynchronous operation deadline exceeded"))
    }
}
