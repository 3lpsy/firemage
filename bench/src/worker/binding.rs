use super::procfs::ProcError;
use super::tracker::{Key, Tracker};
use super::validate::{SCHEMA, SCOPE, validate_evidence};
use super::writer::Writer;
use crate::error::{Failure, Outcome};
use crate::metrics::ProcessRecord;
use serde_json::{Value, json};

impl Tracker {
    /// Binds the one newly evidenced writer once it carries its policy, or `None` while none is seen.
    pub fn bind(&mut self) -> Outcome<Option<Key>> {
        let pending: Vec<Key> = self
            .writers
            .iter()
            .filter(|writer| !self.bound.contains(&writer.key) && writer.latest.is_some())
            .map(|writer| writer.key)
            .collect();
        if pending.is_empty() && self.reasons.is_empty() {
            return Ok(None);
        }
        let refused = || {
            Failure::failed(format!(
                "cannot bind one evidenced confined writer: {}",
                self.reasons.join("; ")
            ))
        };
        if pending.len() != 1 || !self.reasons.is_empty() {
            return Err(refused());
        }
        let key = pending[0];
        let stat = self
            .proc
            .stat(key.0)
            .map_err(|error| Failure::failed(error.message()))?;
        if stat.start != key.1 || stat.state == "Z" {
            return Err(Failure::failed(
                "confined writer identity changed before admission",
            ));
        }
        self.observe(&record_of(&stat), true, true);
        if !self.reasons.is_empty()
            || self
                .writer(key)
                .is_some_and(|writer| writer.initial.is_none())
        {
            return Err(Failure::failed(format!(
                "cannot bind one evidenced confined writer: {}",
                self.reasons.join("; ")
            )));
        }
        self.bound.push(key);
        Ok(Some(key))
    }

    /// Freezes a live writer's final observation after its synchronization was verified.
    pub fn checkpoint(&mut self, key: Key) -> Outcome<()> {
        let stat = self
            .proc
            .stat(key.0)
            .map_err(|error| Failure::failed(error.message()))?;
        if stat.start != key.1 || stat.state == "Z" {
            return Err(Failure::failed(
                "confined writer exited before its final observation",
            ));
        }
        self.observe(&record_of(&stat), true, false);
        let writer = self
            .writer(key)
            .ok_or_else(|| Failure::failed("checkpoint of an untracked writer"))?;
        writer.final_ = writer.latest;
        Ok(())
    }

    pub fn ensure_exited(&mut self, key: Key) -> Outcome<()> {
        match self.proc.stat(key.0) {
            Ok(stat) if stat.start == key.1 && stat.state != "Z" => {
                return Err(Failure::failed("confined writer exit was not confirmed"));
            }
            Ok(_) | Err(ProcError::Gone) => {}
            Err(ProcError::Invalid(message)) => return Err(Failure::failed(message)),
        }
        self.writer(key)
            .ok_or_else(|| Failure::failed("exit of an untracked writer"))?
            .exited = true;
        Ok(())
    }

    pub fn evidence(&self) -> Value {
        let status = if self.reasons.is_empty() {
            "collecting"
        } else {
            "incomplete"
        };
        let writers: Vec<Value> = self.writers.iter().map(Writer::value).collect();
        json!({"schema": SCHEMA, "status": status, "writers": writers, "reasons": self.reasons, "scope": SCOPE})
    }

    /// The final evidence: complete only when it validates; otherwise the reason is retained.
    pub fn finish(&mut self) -> Value {
        let mut value = self.evidence();
        value["status"] = json!("complete");
        if let Err(error) = validate_evidence(&value, true) {
            self.fail(&error.message);
            value = self.evidence();
        }
        value
    }
}

fn record_of(stat: &super::procfs::Stat) -> ProcessRecord {
    ProcessRecord {
        pid: stat.pid,
        parent: 0,
        start: stat.start,
        state: stat.state.clone(),
        cpu_ns: 0,
        rss: stat.rss,
        vsize: stat.vsize,
        threads: stat.threads,
        io: None,
    }
}
