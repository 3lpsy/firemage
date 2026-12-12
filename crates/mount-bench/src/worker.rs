use crate::{config::Config, endpoint::Peer};
use firemage_mount_types::{MountDefinition, MountSource, SyncOperation};
use firemage_mount_worker::{WorkerConfig, WorkerHandle};
use serde_json::{Value, json};
use std::{collections::BTreeMap, io, os::unix::fs::MetadataExt, path::PathBuf, time::Instant};

pub struct Worker {
    config: Config,
    path: PathBuf,
    handle: WorkerHandle,
    peers: Vec<Option<Peer>>,
    operations: BTreeMap<String, (Instant, Instant, usize)>,
    completed: BTreeMap<String, Value>,
    run: String,
}
impl Worker {
    pub fn open(config: Config, path: PathBuf) -> io::Result<Self> {
        let root = config.root.join("source");
        let metadata = std::fs::metadata(&root)?;
        let definition = MountDefinition {
            name: "benchmark".into(),
            source: MountSource::Local {
                path: root.to_string_lossy().into_owned(),
            },
            ignore: config.ignore.clone(),
            include: config.include.clone(),
            conflict_policy: config.conflict_policy,
            limits: config.limits.clone(),
            permissions: config.permissions.clone(),
        };
        let handle = WorkerHandle::spawn(WorkerConfig {
            address_space_mib: 2048,
            pending_ignores: vec![],
            definition,
            state_dir: config.root.join("state"),
            local_root: Some(root),
            local_identity: Some((metadata.dev(), metadata.ino())),
        })?;
        let count = config.attachments;
        let mut worker = Self {
            config,
            path,
            handle,
            peers: (0..count).map(|_| None).collect(),
            operations: BTreeMap::new(),
            completed: BTreeMap::new(),
            run: uuid::Uuid::new_v4().to_string(),
        };
        for index in 0..count {
            worker.attach(index)?;
        }
        Ok(worker)
    }
    pub fn attach(&mut self, index: usize) -> io::Result<()> {
        self.config.guest(index)?;
        if self.peers[index].is_some() {
            self.detach(index)?;
        }
        let (peer, socket) = Peer::spawn(&self.path, index, None)?;
        let name = format!("guest-{index}");
        self.handle
            .attach_generation(name.clone(), name, 1, socket, self.config.direction, 1)?;
        self.peers[index] = Some(peer);
        Ok(())
    }
    pub fn detach(&mut self, index: usize) -> io::Result<()> {
        self.config.guest(index)?;
        self.handle.detach(&format!("guest-{index}"))?;
        self.peers[index] = None;
        Ok(())
    }
    pub fn start(&mut self, index: usize, timeout_ms: u64) -> io::Result<Value> {
        self.admit(index, crate::command::duration(timeout_ms)?)
    }
    pub fn background_start(&mut self, index: usize) -> io::Result<Value> {
        self.admit(index, std::time::Duration::ZERO)
    }
    fn admit(&mut self, index: usize, timeout: std::time::Duration) -> io::Result<Value> {
        self.config.guest(index)?;
        if self.operations.len() >= 64 {
            return Err(io::Error::other(
                "acknowledge completed operations before starting more",
            ));
        }
        let start = Instant::now();
        let key = self.handle.client()?.start_sync(
            &format!("guest-{index}"),
            false,
            SyncOperation {
                run_token: self.run.clone(),
                binding_generation: 1,
                operation_id: uuid::Uuid::new_v4().to_string(),
            },
            false,
            timeout,
        )?;
        let admitted = Instant::now();
        self.operations
            .insert(key.clone(), (start, admitted, index));
        Ok(
            json!({"operation_id":key,"admission_ns":admitted.duration_since(start).as_nanos() as u64}),
        )
    }
    pub fn poll(&mut self, key: &str) -> io::Result<Value> {
        if let Some(result) = self.completed.get(key) {
            return Ok(result.clone());
        }
        let &(start, admitted, index) = self
            .operations
            .get(key)
            .ok_or_else(|| io::Error::other("unknown operation ID"))?;
        let Some(result) = self.handle.client()?.poll_sync(key)? else {
            return Ok(json!({"done":false}));
        };
        let status = self.handle.status()?;
        let diagnostic = status.diagnostics.get(&format!("guest-{index}"));
        let committed = matches!(result, firemage_mount_worker::SyncResult::Committed { .. });
        let observed_elapsed = start.elapsed().as_nanos() as u64;
        let reply = json!({"done":true,"outcome":{"ok":committed,"result":{"worker_result":result,"diagnostics":diagnostic,
            "activity":diagnostic.map(|value| &value.activity), "elapsed_ns":start.elapsed().as_nanos() as u64,
            "completion_observed_ns":observed_elapsed,"diagnostics_observation":"current-at-completion-poll",
            "admission_ns":admitted.duration_since(start).as_nanos() as u64},
            "error":if committed { None } else { Some(format!("{result:?}")) }}});
        self.completed.insert(key.to_owned(), reply.clone());
        Ok(reply)
    }
    pub fn cancel(&mut self, key: &str) -> io::Result<()> {
        if !self.operations.contains_key(key) {
            return Err(io::Error::other("unknown operation ID"));
        }
        self.handle.client()?.cancel_sync(key)
    }
    pub fn acknowledge(&mut self, key: &str) -> io::Result<()> {
        if !self.operations.contains_key(key) {
            return Err(io::Error::other("unknown operation ID"));
        }
        if !self.poll(key)?["done"].as_bool().unwrap_or(false) {
            return Err(io::Error::other("operation still running"));
        }
        self.handle.client()?.acknowledge_sync(key)?;
        self.operations.remove(key);
        self.completed.remove(key);
        Ok(())
    }
    pub fn sync(
        &mut self,
        index: usize,
        timeout_ms: u64,
        cancel: Option<u64>,
    ) -> io::Result<Value> {
        let deadline = crate::timer::deadline(timeout_ms)?;
        let cancel_at = cancel.map(crate::timer::deadline).transpose()?;
        let key = self.start(index, timeout_ms)?["operation_id"]
            .as_str()
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "worker start reply has no operation ID",
                )
            })?
            .to_owned();
        let mut canceled = false;
        loop {
            let reply = self.poll(&key)?;
            if reply["done"].as_bool() == Some(true) {
                self.acknowledge(&key)?;
                return Ok(reply["outcome"].clone());
            }
            if Instant::now() >= deadline {
                self.cancel(&key)?;
                return Ok(
                    json!({"ok":false,"error":"worker benchmark timeout; cancellation requested",
                    "result":{"operation_id":key,"requires_acknowledgment":true}}),
                );
            }
            if !canceled && cancel_at.is_some_and(|at| Instant::now() >= at) {
                self.cancel(&key)?;
                canceled = true;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
    pub fn disconnect_source(&mut self) -> io::Result<()> {
        let epoch = self.handle.status()?.source_epoch;
        self.handle.disconnect_source(epoch)
    }
    pub fn status(&mut self) -> io::Result<Value> {
        Ok(json!({"worker":self.handle.status()?,"pids":self.pids()}))
    }
    pub fn pids(&self) -> Vec<Value> {
        crate::process::tree(
            &self
                .peers
                .iter()
                .filter_map(|peer| peer.as_ref().map(|peer| peer.child.id()))
                .collect::<Vec<_>>(),
        )
    }
}
