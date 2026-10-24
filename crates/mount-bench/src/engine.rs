use crate::{
    config::{Config, Mode},
    endpoint::{self, Guest, Peer},
    progress::{Channel, Observer},
};
use firemage_mount_sync::{Coordinator, Endpoint, OperationContext};
use serde_json::{Value, json};
use std::{io, path::PathBuf, sync::Arc, time::Instant};

pub struct Engine {
    config: Config,
    path: PathBuf,
    coordinator: Coordinator,
    source: Option<Box<dyn Endpoint>>,
    guests: Vec<Option<Guest>>,
    peers: Vec<Option<Peer>>,
    last: Value,
    activity: Option<Arc<Channel>>,
}
impl Engine {
    pub fn open(config: Config, path: PathBuf, activity: Option<Arc<Channel>>) -> io::Result<Self> {
        let coordinator = Coordinator::open(
            &config.root.join("state"),
            config.limits.clone(),
            config.conflict_policy,
        )?;
        let count = config.attachments;
        let mut engine = Self {
            config,
            path,
            coordinator,
            source: None,
            guests: (0..count).map(|_| None).collect(),
            peers: (0..count).map(|_| None).collect(),
            last: Value::Null,
            activity,
        };
        engine.restore_source()?;
        for index in 0..count {
            engine.attach(index)?;
        }
        Ok(engine)
    }
    pub fn sync(
        &mut self,
        request_id: &str,
        index: usize,
        timeout_ms: u64,
        cancel: Option<u64>,
        yield_after: Option<u64>,
        revoke: Option<u64>,
    ) -> io::Result<Value> {
        self.config.guest(index)?;
        if revoke.is_some() && self.config.mode != Mode::S3 {
            return Err(io::Error::other("timed source revocation requires S3 mode"));
        }
        let context = OperationContext::new(
            &self.config.limits,
            Some(crate::timer::deadline(timeout_ms)?),
        )?;
        let timer = crate::timer::Timer::start(
            context.clone(),
            cancel,
            yield_after,
            revoke,
            self.config
                .object_source
                .as_ref()
                .map(|source| source.revocation()),
            timeout_ms,
        )?;
        let source = self
            .source
            .as_mut()
            .ok_or_else(|| io::Error::other("source disconnected"))?;
        let guest = self.guests[index]
            .as_mut()
            .ok_or_else(|| io::Error::other("attachment detached"))?;
        let guest_endpoint = guest.endpoint_mut();
        self.coordinator
            .set_operation_context(Some(context.clone()));
        let observer = self
            .activity
            .as_ref()
            .map(|channel| Observer::start(channel.clone(), context.clone(), request_id, index))
            .transpose()?;
        let before = crate::process::io_counters();
        let start = Instant::now();
        let result = self.coordinator.synchronize(
            &format!("guest-{index}"),
            &mut **source,
            guest_endpoint,
            self.config.direction,
        );
        let elapsed = start.elapsed().as_nanos().min(u64::MAX as u128) as u64;
        let observation = observer.map(Observer::finish);
        drop(timer);
        let activity = context.activity()?;
        let issues = json!({"source":source.scan_issues(),"destination":guest_endpoint.scan_issues(),"deferred":self.coordinator.deferred_issues()});
        let details = json!({"revision":result.as_ref().ok(), "activity":activity, "issues":issues,
            "skipped_count":source.skipped().len() + guest_endpoint.skipped().len(),
            "elapsed_ns":elapsed,"process_io":crate::process::delta(before)});
        let interruption = result.as_ref().err().and_then(|error| {
            use firemage_mount_sync::{WorkInterruption, work_interruption_kind};
            work_interruption_kind(error).map(|kind| match kind {
                WorkInterruption::Canceled => "canceled",
                WorkInterruption::Yielded => "yielded",
                WorkInterruption::BudgetExhausted => "budget-exhausted",
            })
        });
        self.last = json!({"ok":result.is_ok(),"result":details,"interruption":interruption,
            "reconnect_required":guest.is_reconnect_required(),
            "error":result.err().map(|error| error.to_string())});
        if let Some(observation) = observation {
            self.last["live_activity"] =
                serde_json::to_value(observation).map_err(io::Error::other)?;
        }
        Ok(self.last.clone())
    }
    pub fn attach(&mut self, index: usize) -> io::Result<()> {
        let path = self.config.guest(index)?;
        self.detach(index)?;
        if self.config.mode == Mode::Local {
            self.guests[index] = Some(Guest::Local(Box::new(endpoint::filesystem(
                &self.config,
                &path,
            )?)));
        } else {
            let (peer, endpoint) =
                endpoint::connect(&self.config, &self.path, index, self.activity.as_deref())?;
            self.peers[index] = Some(peer);
            self.guests[index] = Some(endpoint);
        }
        Ok(())
    }
    pub fn detach(&mut self, index: usize) -> io::Result<()> {
        self.config.guest(index)?;
        self.guests[index] = None;
        self.peers[index] = None;
        Ok(())
    }
    pub fn disconnect_source(&mut self) {
        self.source = None;
    }
    pub fn restore_source(&mut self) -> io::Result<()> {
        if let Some(source) = &self.config.object_source {
            source.set_revoked(false);
        }
        if self.source.is_none() {
            self.source = Some(if self.config.mode == Mode::S3 {
                crate::object_source::open(&self.config)?
            } else {
                Box::new(endpoint::filesystem(
                    &self.config,
                    &self.config.root.join("source"),
                )?)
            });
        }
        Ok(())
    }
    pub fn revoke_source(&mut self) -> io::Result<()> {
        self.config
            .object_source
            .as_ref()
            .ok_or_else(|| io::Error::other("source revocation requires S3 mode"))?
            .set_revoked(true);
        Ok(())
    }
    pub fn reopen(&mut self) -> io::Result<()> {
        self.coordinator = Coordinator::open(
            &self.config.root.join("state"),
            self.config.limits.clone(),
            self.config.conflict_policy,
        )?;
        Ok(())
    }
    pub fn status(&self) -> Value {
        json!({"revision":self.coordinator.revision(), "last":self.last,"pids":self.pids()})
    }
    pub fn pids(&self) -> Vec<Value> {
        let mut processes = crate::process::tree(
            &self
                .peers
                .iter()
                .filter_map(|peer| peer.as_ref().map(|peer| peer.child.id()))
                .collect::<Vec<_>>(),
        );
        for process in &mut processes {
            if process["role"] == "endpoint"
                && let Some(index) = self.peers.iter().position(|peer| {
                    peer.as_ref()
                        .is_some_and(|peer| process["pid"].as_u64() == Some(peer.child.id() as u64))
                })
            {
                process["attachment"] = json!(index);
            }
        }
        processes
    }
}
