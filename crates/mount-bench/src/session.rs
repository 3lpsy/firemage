use crate::{
    command::Command,
    config::{Config, Mode},
    engine::Engine,
    progress::Channel,
    worker::Worker,
};
use serde_json::{Value, json};
use std::{io, path::PathBuf, sync::Arc};

enum Backend {
    Direct(Box<Engine>),
    Worker(Box<Worker>),
}
pub struct Session {
    config: Config,
    path: PathBuf,
    backend: Option<Backend>,
    activity: Option<Arc<Channel>>,
    _batch_timing: Option<crate::timing::Reporter>,
}
impl Session {
    pub fn open(mut config: Config, path: PathBuf) -> io::Result<Self> {
        let activity = config
            .activity_fd
            .take()
            .map(Channel::inherit)
            .transpose()?
            .map(Arc::new);
        let batch_timing = if config.batch_timing {
            Some(crate::timing::Reporter::start(
                activity
                    .clone()
                    .ok_or_else(|| io::Error::other("missing timing channel"))?,
                None,
            )?)
        } else {
            None
        };
        let mut session = Self {
            config,
            path,
            backend: None,
            activity,
            _batch_timing: batch_timing,
        };
        session.reopen()?;
        Ok(session)
    }
    fn reopen(&mut self) -> io::Result<()> {
        self.backend = None;
        self.backend = Some(if self.config.mode == Mode::Worker {
            Backend::Worker(Box::new(Worker::open(
                self.config.clone(),
                self.path.clone(),
            )?))
        } else {
            Backend::Direct(Box::new(Engine::open(
                self.config.clone(),
                self.path.clone(),
                self.activity.clone(),
            )?))
        });
        Ok(())
    }
    pub fn hello(&self) -> Value {
        let pids = match self.backend.as_ref() {
            Some(Backend::Direct(engine)) => engine.pids(),
            Some(Backend::Worker(worker)) => worker.pids(),
            None => vec![],
        };
        let mut capabilities = vec![
            "sync",
            "warm-session",
            "reopen",
            "reconnect",
            "cancel",
            "diagnostics",
        ];
        if self.config.mode == Mode::Worker {
            capabilities.extend([
                "worker",
                "async",
                "start",
                "background-start",
                "poll",
                "acknowledge",
                "multi-attachment",
            ]);
        }
        if self.config.mode == Mode::S3 {
            capabilities.extend(["s3", "revoke-source"]);
        }
        if self.config.mode != Mode::Worker {
            capabilities.push("live-activity");
        }
        if cfg!(feature = "benchmark-faults")
            && matches!(self.config.mode, Mode::Local | Mode::Protocol)
        {
            capabilities.push("batch-timing-v2");
        }
        let mut capabilities: Vec<String> = capabilities.into_iter().map(str::to_owned).collect();
        capabilities.extend(
            crate::fault::points()
                .iter()
                .map(|point| format!("fault:{point}")),
        );
        json!({"schema":1,"type":"ready","pids":pids,"capabilities":capabilities,"fault_points":crate::fault::points(),"audit_interval_ms":30000})
    }
    pub fn execute(&mut self, request_id: &str, command: Command) -> io::Result<Value> {
        if matches!(command, Command::Reopen) {
            if let Some(Backend::Direct(engine)) = &mut self.backend {
                engine.reopen()?;
            } else {
                self.reopen()?;
            }
            return Ok(self.hello());
        }
        if matches!(command, Command::RestoreSource) && self.config.mode == Mode::Worker {
            self.reopen()?;
            return Ok(self.hello());
        }
        let backend = self
            .backend
            .as_mut()
            .ok_or_else(|| io::Error::other("session is closed"))?;
        match (backend, command) {
            (
                Backend::Direct(engine),
                Command::Sync {
                    attachment,
                    timeout_ms,
                    cancel_after_ms,
                    yield_after_ms,
                    revoke_after_ms,
                },
            ) => engine.sync(
                request_id,
                attachment,
                timeout_ms,
                cancel_after_ms,
                yield_after_ms,
                revoke_after_ms,
            ),
            (
                Backend::Worker(worker),
                Command::Sync {
                    attachment,
                    timeout_ms,
                    cancel_after_ms,
                    yield_after_ms: None,
                    revoke_after_ms: None,
                },
            ) => worker.sync(attachment, timeout_ms, cancel_after_ms),
            (
                Backend::Worker(worker),
                Command::Start {
                    attachment,
                    timeout_ms,
                },
            ) => worker.start(attachment, timeout_ms),
            (Backend::Worker(worker), Command::BackgroundStart { attachment }) => {
                worker.background_start(attachment)
            }
            (Backend::Worker(worker), Command::Poll { operation_id }) => worker.poll(&operation_id),
            (Backend::Worker(worker), Command::Cancel { operation_id }) => {
                worker.cancel(&operation_id)?;
                Ok(json!({}))
            }
            (Backend::Worker(worker), Command::Acknowledge { operation_id }) => {
                worker.acknowledge(&operation_id)?;
                Ok(json!({}))
            }
            (Backend::Direct(engine), Command::Status) => Ok(engine.status()),
            (Backend::Worker(worker), Command::Status) => worker.status(),
            (
                Backend::Direct(engine),
                Command::Attach { attachment } | Command::Reconnect { attachment },
            ) => {
                engine.attach(attachment)?;
                Ok(json!({}))
            }
            (
                Backend::Worker(worker),
                Command::Attach { attachment } | Command::Reconnect { attachment },
            ) => {
                worker.attach(attachment)?;
                Ok(json!({}))
            }
            (Backend::Direct(engine), Command::Detach { attachment }) => {
                engine.detach(attachment)?;
                Ok(json!({}))
            }
            (Backend::Worker(worker), Command::Detach { attachment }) => {
                worker.detach(attachment)?;
                Ok(json!({}))
            }
            (Backend::Direct(engine), Command::DisconnectSource) => {
                engine.disconnect_source();
                Ok(json!({}))
            }
            (Backend::Worker(worker), Command::DisconnectSource) => {
                worker.disconnect_source()?;
                Ok(json!({}))
            }
            (Backend::Direct(engine), Command::RevokeSource) => {
                engine.revoke_source()?;
                Ok(json!({}))
            }
            (Backend::Direct(engine), Command::RestoreSource) => {
                engine.restore_source()?;
                Ok(json!({}))
            }
            (_, Command::Shutdown) => {
                self.backend = None;
                Ok(json!({}))
            }
            _ => Err(io::Error::other(
                "command unavailable for this benchmark mode",
            )),
        }
    }
}
