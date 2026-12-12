#![allow(unsafe_code)]
use crate::CredentialRuntime;
use firemage_wire::IdentityStatus;
use std::{collections::HashMap, sync::Arc};
use tokio::sync::Mutex;

type GroupKey = (String, String, bool);
type Groups<T> = Arc<Mutex<HashMap<GroupKey, T>>>;

#[derive(Clone, Copy)]
pub(super) struct Unlocked<'a> {
    pub identity: &'a str,
    pub material: &'a zeroize::Zeroizing<Vec<u8>>,
    pub lease: &'a UnlockLease,
}

#[derive(Clone, Debug)]
pub(super) struct UnlockLease {
    pub token: String,
    pub cancel: tokio_util::sync::CancellationToken,
    pub owner: String,
    pub process_start: String,
    pub expires_at: Option<std::time::Instant>,
}

#[derive(Clone)]
pub(super) enum Worker {
    #[cfg(test)]
    Test(super::tests::TestWorker),
    Ssh(firemage_identity_ssh::SshWorker),
    Tls(firemage_identity_tls::TlsWorker),
}
impl Worker {
    pub fn is_alive(&self) -> bool {
        match self {
            #[cfg(test)]
            Self::Test(worker) => worker.is_alive(),
            Self::Ssh(worker) => worker.is_alive(),
            Self::Tls(worker) => worker.is_alive(),
        }
    }
    pub async fn stop(&self) {
        match self {
            #[cfg(test)]
            Self::Test(worker) => worker.stop().await,
            Self::Ssh(worker) => worker.stop().await,
            Self::Tls(worker) => worker.stop().await,
        }
    }
}
pub(super) struct Active {
    pub instance: String,
    pub metadata: firemage_wire::ManagedIdentity,
    pub owner: String,
    pub vm: String,
    pub run: Option<String>,
    pub process_start: String,
    pub identity: String,
    pub generation: u64,
    pub require_host_bound: bool,
    pub configuration_hash: String,
    pub binding_revision: u64,
    pub trust_generations: HashMap<String, u64>,
    pub worker: Worker,
    pub bindings: Vec<String>,
    pub expires_at: Option<std::time::Instant>,
    pub unlock_token: Option<String>,
    /// Routes the worker's relayed stderr to this VM's log while the worker is active.
    pub _vm_log: Option<firemage_logging::WorkerVms>,
}
#[derive(Clone)]
pub(super) struct Failure {
    pub projection: bool,
    pub detail: String,
    pub status: IdentityStatus,
    pub next_retry_at: Option<i64>,
}
#[derive(Debug)]
pub(super) struct Capacity;
impl std::fmt::Display for Capacity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("credential worker capacity reached for this VM; disable unused grants or raise the host limit")
    }
}
impl std::error::Error for Capacity {}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PublishedProjection {
    pub process_start: String,
    pub revision: u64,
    pub configuration: String,
    pub workers: std::collections::BTreeMap<String, String>,
}
#[derive(Clone, Default)]
pub struct Credentials {
    pub(super) projections: Arc<Mutex<HashMap<String, Option<PublishedProjection>>>>,
    pub(super) runs: Arc<Mutex<HashMap<String, tokio_util::sync::CancellationToken>>>,
    pub(super) active: Groups<Active>,
    pub(super) locked: Arc<Mutex<std::collections::HashSet<(String, String)>>>,
    pub(super) leases: Arc<Mutex<HashMap<(String, String), UnlockLease>>>,
    pub(super) failures: Groups<Failure>,
}
impl CredentialRuntime {
    pub(crate) fn credential_worker_identity(&self) -> anyhow::Result<(u32, u32)> {
        let policy = self.config().credential_workers.clone().unwrap_or_default();
        policy.validate()?;
        let uid = policy.uid.unwrap_or_else(|| unsafe { libc::geteuid() });
        let gid = policy.gid.unwrap_or_else(|| unsafe { libc::getegid() });
        anyhow::ensure!(
            uid > 0 && gid > 0,
            "set credential_workers.uid and credential_workers.gid to a non-root worker identity"
        );
        Ok((uid, gid))
    }
    pub(crate) async fn live_identity_status(
        &self,
        owner: &str,
        id: &str,
    ) -> Option<IdentityStatus> {
        let workers = self.credential_runtime.active.lock().await;
        for active in workers.values().filter(|active| {
            active.owner == owner && active.identity == id && active.worker.is_alive()
        }) {
            if self
                .credential_runtime
                .ensure_active_unlock(active)
                .await
                .is_ok()
            {
                return Some(IdentityStatus::Ready);
            }
        }
        None
    }
}
