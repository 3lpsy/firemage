use crate::KeyLoad;
use firemage_identity_worker::Worker;
use firemage_worker_sandbox::WorkerProgram;
use std::{
    collections::HashSet,
    os::{fd::AsRawFd, unix::net::UnixStream},
    sync::Arc,
};
use zeroize::Zeroizing;

#[derive(Clone)]
pub struct SshWorker {
    worker: Worker,
    bindings: Arc<HashSet<String>>,
}
impl SshWorker {
    pub async fn launch(
        uid: u32,
        gid: u32,
        label: String,
        keys: Vec<KeyLoad>,
    ) -> anyhow::Result<Self> {
        anyhow::ensure!(
            !keys.is_empty() && keys.len() <= 32,
            "invalid SSH worker key count"
        );
        let mut bindings = HashSet::new();
        for key in &keys {
            key.encode()?;
            for policy in &key.policies {
                anyhow::ensure!(
                    bindings.insert(policy.binding_id.clone()),
                    "duplicate SSH binding"
                );
            }
        }
        let encoded = Zeroizing::new(serde_json::to_vec(&keys)?);
        drop(keys);
        let worker = Worker::launch(uid, gid, label, WorkerProgram::IdentitySsh, encoded).await?;
        Ok(Self {
            worker,
            bindings: Arc::new(bindings),
        })
    }
    pub fn events(&self) -> tokio::sync::broadcast::Receiver<firemage_identity_worker::Event> {
        self.worker.events()
    }
    pub fn is_alive(&self) -> bool {
        self.worker.is_alive()
    }
    pub async fn connect(&self, binding: &str) -> anyhow::Result<tokio::net::UnixStream> {
        anyhow::ensure!(
            self.bindings.contains(binding),
            "SSH binding is unavailable"
        );
        let (parent, child) = UnixStream::pair()?;
        parent.set_nonblocking(true)?;
        self.worker
            .send(binding.as_bytes(), child.as_raw_fd())
            .await?;
        Ok(tokio::net::UnixStream::from_std(parent)?)
    }
    pub async fn stop(&self) {
        self.worker.stop().await;
    }
}
