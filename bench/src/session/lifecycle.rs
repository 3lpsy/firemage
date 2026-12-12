use super::probe::Session;
use crate::control::{cleanup, join_within, stop_group};
use crate::error::{Failure, Outcome};
use crate::metrics::ActivityReceiver;
use serde_json::{Value, json};
use std::time::Duration;

impl Session {
    /// Refuses a probe that lacks a capability; missing coverage is incomplete, not failed.
    pub fn require(&self, features: &[&str]) -> Outcome<()> {
        let missing: Vec<&str> = features
            .iter()
            .copied()
            .filter(|feature| !self.capabilities.contains(*feature))
            .collect();
        if !missing.is_empty() {
            return Err(Failure::unsupported(format!(
                "required probe capabilities unavailable: {}",
                missing.join(", ")
            )));
        }
        Ok(())
    }

    /// The probe's owned processes, rebinding batch timing to them.
    pub fn pids(&mut self) -> Outcome<Value> {
        let timeout = self.bounded(30.0)?;
        let value = self.request("status", json!({}), false, timeout)?;
        let default = json!([{"pid": self.child.id(), "role": "probe"}]);
        let pids = value["result"]
            .get("pids")
            .or_else(|| self.hello.get("pids"))
            .cloned()
            .unwrap_or(default);
        if let Some(batch) = &self.batch {
            batch.bind(&pids, u64::from(self.child.id()));
        }
        Ok(pids)
    }

    /// Asks the probe to shut down, then stops its process group and drains its log, as cleanup.
    pub fn close(&mut self) -> Outcome<()> {
        if self.closed {
            return Ok(());
        }
        self.closed = true;
        cleanup(|| self.shut_down())
    }

    fn shut_down(&mut self) -> Outcome<()> {
        if matches!(self.child.try_wait(), Ok(None)) {
            let _ = self.request("shutdown", json!({}), true, 10.0);
        }
        let stopped = stop_group(&mut self.child, Duration::from_secs(10));
        self.stdin = None;
        if let Some(thread) = self.log_thread.take() {
            // The log thread ends with the probe's stderr; a stuck one is abandoned, not awaited.
            let _ = join_within(thread, Duration::from_secs(10), "probe log reader");
        }
        let activity = self
            .activity
            .as_mut()
            .map(ActivityReceiver::close)
            .transpose();
        stopped?;
        activity.map(|_| ())
    }

    /// Runs `body` with this session, then closes it; failures carry the session's samples.
    pub fn scoped<T>(mut self, body: impl FnOnce(&mut Self) -> Outcome<T>) -> Outcome<T> {
        let result = body(&mut self);
        let closed = self.close();
        match (result, closed) {
            (Err(error), _) => Err(error.with_samples(&self.samples)),
            (Ok(_), Err(error)) => Err(error.with_samples(&self.samples)),
            (Ok(value), Ok(())) => Ok(value),
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if !self.closed {
            let _ = self.close();
        }
    }
}
