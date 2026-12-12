use firemage_svcmap_worker::WorkerHandle;
use firemage_wire::ServiceMapDefinition;
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    os::fd::OwnedFd,
    sync::{Arc, Mutex, atomic::AtomicBool},
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio_util::sync::CancellationToken;

#[derive(Clone, Default)]
pub struct Services {
    pub blocked_vms: Arc<Mutex<BTreeSet<String>>>,
    pub maps: Arc<tokio::sync::Mutex<BTreeMap<String, Map>>>,
    pub enabled: Arc<AtomicBool>,
    pub errors: Arc<tokio::sync::Mutex<BTreeMap<String, String>>>,
    pub host_connections: Arc<tokio::sync::OnceCell<Arc<Semaphore>>>,
    pub host_udp: Arc<tokio::sync::OnceCell<Arc<Semaphore>>>,
}
pub struct Map {
    pub worker: Arc<WorkerHandle>,
    pub session: Arc<Session>,
    pub tls_digest: [u8; 32],
    pub certificates: Vec<firemage_wire::ServiceCertificateStatus>,
}
#[derive(Clone)]
pub struct Target {
    pub cancel: CancellationToken,
    pub tasks: tokio_util::task::TaskTracker,
    pub vm_id: String,
    pub run_id: Option<String>,
    pub pid: i32,
    pub process_start: String,
    pub gateway: std::net::IpAddr,
    pub address: std::net::IpAddr,
    pub port: u16,
}
#[derive(Clone)]
pub struct Context {
    pub id: String,
    pub route_id: String,
    pub target: Target,
    pub started_at_ms: i64,
}
pub struct Lease {
    pub context: Context,
    pub socket: OwnedFd,
    pub _permits: Vec<OwnedSemaphorePermit>,
}
pub struct Session {
    pub blocked_vms: Arc<Mutex<BTreeSet<String>>>,
    pub id: String,
    pub owner: String,
    pub definition: ServiceMapDefinition,
    pub record_client_addresses: bool,
    pub generation: u64,
    pub revision: std::sync::atomic::AtomicI64,
    pub targets: Mutex<BTreeMap<String, Target>>,
    pub active: AtomicBool,
    pub cancel: CancellationToken,
    pub tasks: tokio_util::task::TaskTracker,
    pub db: firemage_queries::DatabaseConnection,
    pub permits: Arc<Semaphore>,
    pub host_permits: Arc<Semaphore>,
    pub udp_host_permits: Arc<Semaphore>,
    pub leases: Mutex<BTreeMap<u64, Lease>>,
    pub udp_budget: Mutex<super::udp_budget::Budget>,
    pub udp_contexts: Mutex<BTreeMap<u64, Context>>,
    pub closed: Mutex<VecDeque<(u64, Context)>>,
    pub last_events: Mutex<BTreeMap<u64, firemage_wire::ServiceEvent>>,
    pub pending_events: Mutex<BTreeMap<u64, firemage_wire::ServiceEvent>>,
    /// Routes the worker's relayed lines to the target VMs; follows `targets`.
    pub worker_vms: Option<firemage_logging::WorkerVms>,
}

impl Session {
    /// A poisoned routing or lease table fences this generation and wakes its teardown task.
    pub(super) fn lock_state<'a, T>(
        &self,
        state: &'a Mutex<T>,
    ) -> std::io::Result<std::sync::MutexGuard<'a, T>> {
        state.lock().map_err(|_| {
            self.active
                .store(false, std::sync::atomic::Ordering::Release);
            self.cancel.cancel();
            std::io::Error::other("service session state unavailable")
        })
    }
}
