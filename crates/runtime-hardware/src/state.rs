use firemage_hardware_broker::{
    bluetooth::{BluetoothAuthority, BluetoothWatcher},
    usbmuxd::{UsbmuxdAuthority, UsbmuxdWatcher},
};
use firemage_hardware_worker::WorkerHandle;
use firemage_wire::{HardwareEndpoints, NetworkIdentity};
use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, AtomicU64},
    },
};
use tokio::sync::{Mutex, OnceCell, Semaphore};
use tokio_util::sync::CancellationToken;

pub(super) type DeviceCounts = Arc<std::sync::Mutex<BTreeMap<(String, uuid::Uuid), Arc<Counts>>>>;

/// The hardware broker's state, owned by the runtime; its clones share it.
#[derive(Clone)]
pub struct Hardware {
    pub(super) instance: Arc<()>,
    pub(super) backends: Arc<OnceCell<Backends>>,
    pub(super) sessions: Arc<Mutex<BTreeMap<String, Active>>>,
    pub(super) counts: Arc<Mutex<BTreeMap<String, Arc<Counts>>>>,
    pub(super) device_counts: DeviceCounts,
    pub(super) discoveries: Arc<Mutex<BTreeMap<uuid::Uuid, Discovery>>>,
    pub(super) enabled: Arc<AtomicBool>,
    pub(super) task: Arc<Mutex<Option<tokio::task::JoinHandle<()>>>>,
    pub(super) cancel: CancellationToken,
    pub(super) permits: Arc<Semaphore>,
    pub(super) raw_guest: super::raw_guest::GuestUsb,
    pub(super) raw: super::raw::RawHardware,
    pub(super) claims: super::claims::Claims,
    deliveries: Arc<std::sync::Mutex<super::guest_env::Deliveries>>,
}
impl Hardware {
    pub(super) fn deliveries(&self) -> std::sync::MutexGuard<'_, super::guest_env::Deliveries> {
        self.deliveries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}
impl Default for Hardware {
    fn default() -> Self {
        Self {
            instance: Arc::new(()),
            backends: Default::default(),
            sessions: Default::default(),
            counts: Default::default(),
            device_counts: Default::default(),
            discoveries: Default::default(),
            enabled: Arc::new(AtomicBool::new(true)),
            task: Default::default(),
            cancel: CancellationToken::new(),
            permits: Arc::new(Semaphore::new(256)),
            raw_guest: Default::default(),
            raw: Default::default(),
            claims: Default::default(),
            deliveries: Default::default(),
        }
    }
}

pub(super) struct Backends {
    pub usbmuxd: Option<Arc<UsbmuxdWatcher>>,
    pub bluetooth: Option<Arc<BluetoothWatcher>>,
}
pub(super) struct Discovery {
    pub owner: String,
    pub expires_at_ms: i64,
}
pub(super) struct Active {
    pub owner: String,
    pub run: Option<String>,
    pub pid: i32,
    pub process_start: String,
    pub identity: NetworkIdentity,
    pub endpoints: HardwareEndpoints,
    pub observations: Vec<uuid::Uuid>,
    pub grants: Vec<firemage_wire::HardwareGrant>,
    pub recording: Arc<AtomicBool>,
    pub usbmuxd: Option<Arc<UsbmuxdAuthority>>,
    pub bluetooth: Option<Arc<BluetoothAuthority>>,
    pub workers: Vec<Arc<WorkerHandle>>,
    pub events: Option<super::monitoring::EventWriter>,
    pub claims: Option<super::claims::ServiceClaims>,
    /// Routes the service workers' lines and exits to the VM's log; dropped last.
    pub logs: Vec<firemage_logging::WorkerVms>,
}
impl Drop for Active {
    fn drop(&mut self) {
        super::stop::stop_authorities(self);
    }
}
pub(super) struct Counts {
    pub active: AtomicU32,
    pub up: AtomicU64,
    pub down: AtomicU64,
    pub permits: Arc<Semaphore>,
}
impl Default for Counts {
    fn default() -> Self {
        Self {
            active: AtomicU32::new(0),
            up: AtomicU64::new(0),
            down: AtomicU64::new(0),
            permits: Arc::new(Semaphore::new(64)),
        }
    }
}
