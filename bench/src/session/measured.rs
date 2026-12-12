use super::probe::Session;
use crate::control::{ensure_running, remaining};
use crate::error::{Failure, Outcome};
use crate::metrics::{Root, Sampler};
use crate::report::progress;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

/// Options for one measured operation: its attachment, whether failure is expected, extra arguments.
pub struct Measure<'a> {
    pub attachment: u64,
    pub allow_error: bool,
    pub timeout_ms: u64,
    pub extra: Value,
    pub on_start: Option<&'a mut dyn FnMut(Instant)>,
}

impl Default for Measure<'_> {
    fn default() -> Self {
        Self {
            attachment: 0,
            allow_error: false,
            timeout_ms: 600_000,
            extra: json!({}),
            on_start: None,
        }
    }
}

pub fn roots_of(pids: &Value) -> Vec<Root> {
    pids.as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            Some(Root {
                pid: item["pid"].as_i64()? as i32,
                role: item["role"].as_str().unwrap_or("probe").to_owned(),
                start: item.get("proc_starttime").and_then(Value::as_u64),
            })
        })
        .collect()
}

pub(super) fn state_of(reply: &Value) -> Option<&str> {
    reply
        .pointer("/result/worker_result/state")
        .and_then(Value::as_str)
}

impl Session {
    /// One measured sync, resumed across yields and reconnects up to 64 passes, with sampled processes.
    pub fn measured(&mut self, mut measure: Measure<'_>) -> Outcome<Value> {
        ensure_running()?;
        let sampler = Sampler::start(roots_of(&self.pids()?), Some(self.root.join("state")), None);
        let started = Instant::now();
        let (mut controller_error, mut stopped) = (None::<String>, None::<Failure>);
        let (mut reconnects, mut passes) = (Vec::new(), Vec::<Value>::new());
        let mut response =
            json!({"ok": false, "error": "synchronization did not return an outcome"});
        let run = (|| -> Outcome<()> {
            let mut deadline = Instant::now() + Duration::from_millis(measure.timeout_ms);
            if let Some(own) = self.deadline {
                deadline = deadline.min(own);
            }
            if let Some(on_start) = measure.on_start.as_mut() {
                on_start(started);
            }
            while passes.len() < 64 {
                progress(None, json!({"attempt": passes.len() + 1}));
                let mut arguments = measure.extra.as_object().cloned().unwrap_or_default();
                let mut budget = (remaining(deadline)? * 1000.0) as u64;
                if self.config["mode"] == "worker" {
                    budget = budget.min(300_000);
                }
                arguments.insert("attachment".into(), json!(measure.attachment));
                arguments.insert("timeout_ms".into(), json!(budget.max(1)));
                // A refused request is controller evidence even when the sync outcome may fail.
                let reply = self.request(
                    "sync",
                    Value::Object(arguments),
                    false,
                    remaining(deadline)?,
                )?;
                response = reply.get("result").cloned().unwrap_or(Value::Null);
                if let Some(activity) = &self.activity {
                    response["activity_observation"] = activity.snapshot();
                }
                passes.push(response.clone());
                let yielded = state_of(&response) == Some("yielded");
                let resumable = yielded
                    || matches!(
                        response.get("interruption").and_then(Value::as_str),
                        Some("budget-exhausted" | "yielded")
                    );
                if !resumable || measure.allow_error {
                    break;
                }
                if Instant::now() >= deadline {
                    controller_error =
                        Some("resumed synchronization exhausted its original deadline".into());
                    break;
                }
                if response.get("reconnect_required") == Some(&json!(true)) {
                    let reconnect_started = Instant::now();
                    if let Some(batch) = &self.batch {
                        batch.rebind();
                    }
                    self.request(
                        "reconnect",
                        json!({"attachment": measure.attachment}),
                        false,
                        remaining(deadline)?,
                    )?;
                    if let Some(batch) = self.batch.clone() {
                        let owned =
                            self.request("status", json!({}), false, remaining(deadline)?)?;
                        batch.bind(
                            owned["result"].get("pids").unwrap_or(&Value::Null),
                            u64::from(self.pid()),
                        );
                        batch.wait_initial(remaining(deadline)?);
                    }
                    reconnects.push(json!({"attachment": measure.attachment, "wall_ns": reconnect_started.elapsed().as_nanos() as u64}));
                    if Instant::now() >= deadline {
                        controller_error = Some(
                            "endpoint reconnect exhausted the original synchronization deadline"
                                .into(),
                        );
                        break;
                    }
                }
            }
            if passes.len() == 64
                && response.get("ok") != Some(&json!(true))
                && !measure.allow_error
            {
                controller_error =
                    Some("resumed synchronization exhausted its 64-pass bound".into());
            }
            Ok(())
        })();
        if let Err(error) = run {
            let reply = error.evidence.sample.clone();
            controller_error = Some(error.label());
            response = reply.unwrap_or_else(|| json!({"ok": false, "error": controller_error}));
            passes.push(response.clone());
            if error.is_stop() {
                stopped = Some(error);
            }
        }
        if let (Some(error), Some(batch)) = (&controller_error, &self.batch) {
            batch.fail(&format!(
                "sync did not complete its timing boundary: {error}"
            ));
        }
        let elapsed = started.elapsed().as_nanos() as u64;
        let processes = sampler.finish()?;
        let resumed = passes[..passes.len().saturating_sub(1)].to_vec();
        let mut sample = json!({"wall_ns": elapsed, "processes": processes, "probe": response, "resumed_passes": resumed, "reconnects": reconnects});
        if let Some(activity) = &self.activity {
            sample["activity_observation"] = activity.snapshot();
        }
        if let Some(error) = &controller_error {
            sample["controller_error"] = json!(error);
        }
        self.samples.push(sample.clone());
        if let Some(error) = stopped {
            return Err(error.with_sample(sample));
        }
        if let Err(error) = ensure_running() {
            return Err(error.with_sample(sample));
        }
        let failed = sample["probe"].get("ok") != Some(&json!(true));
        if (controller_error.is_some() && self.batch.is_some()) || (failed && !measure.allow_error)
        {
            let message = controller_error
                .clone()
                .or_else(|| {
                    sample["probe"]
                        .get("error")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                })
                .unwrap_or_else(|| "synchronization failed".into());
            return Err(Failure::failed(message).with_sample(sample));
        }
        Ok(sample)
    }
}
