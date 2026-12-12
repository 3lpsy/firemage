use firemage_hardware_usbip::{DeviceKey, PreparedUsbfsDevice, UsbHost, UsbWorkerGroup};
use firemage_hardware_worker::{RawUsbCounters, RawUsbWorker, UsbfsWorker};
use firemage_wire::HardwareGrant;
use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
use tokio::sync::{Mutex as AsyncMutex, OnceCell, OwnedSemaphorePermit, Semaphore};
use uuid::Uuid;

#[derive(Clone)]
pub(crate) struct RawHardware {
    pub(crate) host: Arc<OnceCell<Arc<UsbHost>>>,
    pub(crate) active: Arc<AsyncMutex<BTreeMap<(String, Uuid), Active>>>,
    pub(crate) permits: Arc<Semaphore>,
    pub(crate) recovered: Arc<OnceCell<()>>,
    pub operations: Arc<AsyncMutex<()>>,
    pub(super) owners: Arc<Mutex<BTreeMap<Uuid, Arc<PhysicalOwner>>>>,
    pub(super) failures: Arc<Mutex<BTreeMap<(String, Uuid), super::feedback::Failure>>>,
    pub(super) seen: Arc<Mutex<std::collections::BTreeSet<(String, Uuid)>>>,
}

impl Default for RawHardware {
    fn default() -> Self {
        Self {
            host: Default::default(),
            active: Default::default(),
            permits: Arc::new(Semaphore::new(16)),
            recovered: Default::default(),
            operations: Default::default(),
            owners: Default::default(),
            failures: Default::default(),
            seen: Default::default(),
        }
    }
}

pub(crate) struct Active {
    pub grant: HardwareGrant,
    pub row: firemage_orm::hardware_usb_leases::Model,
    pub vm: firemage_orm::vms::Model,
    pub generation: u64,
    pub key: DeviceKey,
    pub alive: Arc<AtomicBool>,
    pub cancel: tokio_util::sync::CancellationToken,
    pub owner: Arc<PhysicalOwner>,
    pub worker: Option<RawUsbWorker>,
    pub adapter: Option<UsbfsWorker>,
    pub recording: bool,
    pub counters: RawUsbCounters,
    pub sampled_at_ms: i64,
    pub(super) counts: Option<super::monitoring::RawCounts>,
    /// Routes the worker pair's lines and exits to the VM's log; dropped last.
    pub(super) _logs: [firemage_logging::WorkerVms; 2],
}

impl Active {
    pub fn revoke(&self) {
        self.alive.store(false, Ordering::Release);
        self.cancel.cancel();
        if let Some(group) = &self.owner.group {
            let _ = group.revoke();
        }
        if let Some(adapter) = &self.adapter {
            adapter.revoke();
        }
        if let Some(worker) = &self.worker {
            worker.revoke();
        }
    }
}

impl Drop for Active {
    fn drop(&mut self) {
        self.revoke();
        self.worker.take();
        self.adapter.take();
    }
}

// The journal map retains the port claim and budget through cancellation and failed restoration.
pub(crate) struct PhysicalOwner {
    pub prepared: Arc<Mutex<PreparedUsbfsDevice>>,
    pub group: Option<Arc<UsbWorkerGroup>>,
    pub _permit: Option<OwnedSemaphorePermit>,
    pub restored: AtomicBool,
}
