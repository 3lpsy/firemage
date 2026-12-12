use super::retained::Retained;
use super::{UsbmuxdBackend, UsbmuxdInventory, UsbmuxdObservation};
use crate::HardwareFence;
use anyhow::{Result, ensure};
use firemage_hardware_usbmuxd::{
    UsbmuxdBroker, UsbmuxdFuture, UsbmuxdReply, UsbmuxdRequest, plist::Value,
};
use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicU64, Ordering},
    },
};
use tokio::sync::mpsc;

#[derive(Clone)]
pub struct UsbmuxdGrant {
    pub synthetic_id: u32,
    pub device_id: uuid::Uuid,
    pub observation: UsbmuxdObservation,
}

pub struct UsbmuxdAuthority {
    grants: BTreeMap<u32, UsbmuxdGrant>,
    inventory: Arc<RwLock<UsbmuxdInventory>>,
    backend: Arc<dyn UsbmuxdBackend>,
    fence: HardwareFence,
    listeners: Mutex<Vec<mpsc::Sender<Value>>>,
    denied: AtomicU64,
    sink: Option<Arc<dyn crate::HardwareSink>>,
}
impl UsbmuxdAuthority {
    /// Only host-resolved enrollment/grant state constructs an authority; it is never deserialized.
    pub fn new(
        grants: Vec<UsbmuxdGrant>,
        inventory: Arc<RwLock<UsbmuxdInventory>>,
        backend: Arc<dyn UsbmuxdBackend>,
    ) -> Result<Self> {
        ensure!(
            !grants.is_empty() && grants.len() <= firemage_hardware_types::MAX_VM_DEVICES,
            "invalid usbmuxd grant count"
        );
        let mut map = BTreeMap::new();
        let mut devices = std::collections::BTreeSet::new();
        let mut observations = std::collections::BTreeSet::new();
        for grant in grants {
            inventory
                .read()
                .map_err(|_| anyhow::anyhow!("usbmuxd inventory unavailable"))?
                .ensure_current(&grant.observation)?;
            ensure!(
                grant.synthetic_id > 0
                    && !grant.device_id.is_nil()
                    && devices.insert(grant.device_id)
                    && observations.insert(grant.observation.id)
                    && !map.contains_key(&grant.synthetic_id),
                "duplicate usbmuxd authorization"
            );
            map.insert(grant.synthetic_id, grant);
        }
        Ok(Self {
            grants: map,
            inventory,
            backend,
            fence: HardwareFence::default(),
            listeners: Mutex::new(Vec::new()),
            denied: AtomicU64::new(0),
            sink: None,
        })
    }
    pub fn with_sink(mut self, sink: Arc<dyn crate::HardwareSink>) -> Self {
        self.sink = Some(sink);
        self
    }
    fn activity(&self, request: &UsbmuxdRequest) -> crate::monitor::Activity {
        use firemage_hardware_types::{HardwareMethod as Method, HardwareOperation as Operation};
        let (operation, device, port) = match request {
            UsbmuxdRequest::ListDevices => (Operation::List, None, None),
            UsbmuxdRequest::Listen => (Operation::Listen, None, None),
            UsbmuxdRequest::Connect { device, port } => (
                Operation::Connect,
                self.grants.get(device).map(|grant| grant.device_id),
                Some(*port),
            ),
            UsbmuxdRequest::ReadPairRecord { udid } => (
                Operation::PairRecord,
                self.grants
                    .values()
                    .find(|grant| grant.observation.udid == *udid)
                    .map(|grant| grant.device_id),
                None,
            ),
            UsbmuxdRequest::ReadBuid => (Operation::ReadBuid, None, None),
        };
        crate::monitor::Activity::new(self.sink.clone(), Method::Usbmuxd, operation, device, port)
    }
    pub fn fence(&self) -> HardwareFence {
        self.fence.clone()
    }
    pub fn denied_count(&self) -> u64 {
        self.denied.load(Ordering::Relaxed)
    }
    pub fn ensure_current(&self) -> Result<()> {
        self.fence.ensure_open()?;
        let inventory = match self.inventory.read() {
            Ok(inventory) => inventory,
            Err(error) => {
                drop(error);
                self.revoke();
                anyhow::bail!("hardware authorization inventory unavailable");
            }
        };
        if self
            .grants
            .values()
            .any(|grant| inventory.ensure_current(&grant.observation).is_err())
        {
            drop(inventory);
            self.revoke();
            anyhow::bail!("usbmuxd authorization observation expired");
        }
        Ok(())
    }
    pub fn revoke(&self) {
        self.fence.revoke();
        self.listeners
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
    }
    fn devices(&self) -> Vec<Value> {
        self.grants
            .values()
            .map(|grant| grant.observation.attached(grant.synthetic_id))
            .collect()
    }
    async fn execute(&self, request: UsbmuxdRequest) -> Result<UsbmuxdReply> {
        self.ensure_current()?;
        let reply = match request {
            UsbmuxdRequest::ListDevices => {
                UsbmuxdReply::Value(Value::dict([("DeviceList", Value::Array(self.devices()))]))
            }
            UsbmuxdRequest::Listen => {
                let (tx, events) = mpsc::channel(32);
                let mut listeners = self
                    .listeners
                    .lock()
                    .map_err(|_| anyhow::anyhow!("usbmuxd listeners unavailable"))?;
                listeners.retain(|sender| !sender.is_closed());
                ensure!(
                    listeners.len() < firemage_hardware_types::MAX_VM_STREAMS,
                    "usbmuxd listener capacity exceeded"
                );
                listeners.push(tx);
                UsbmuxdReply::Listening {
                    initial: self.devices(),
                    events,
                }
            }
            UsbmuxdRequest::Connect { device, port } => {
                ensure!(port > 0, "invalid usbmuxd service port");
                let grant = self
                    .grants
                    .get(&device)
                    .ok_or_else(|| anyhow::anyhow!("usbmuxd device unavailable"))?;
                let connection = self
                    .backend
                    .connect(&grant.observation, port, &self.fence)
                    .await?;
                self.ensure_current()?;
                UsbmuxdReply::Connected(Box::new(Retained {
                    stream: connection.stream,
                    _shutdown: connection.shutdown,
                }))
            }
            UsbmuxdRequest::ReadPairRecord { udid } => {
                let grant = self
                    .grants
                    .values()
                    .find(|grant| grant.observation.udid == udid)
                    .ok_or_else(|| anyhow::anyhow!("usbmuxd device unavailable"))?;
                let value = self
                    .backend
                    .value(
                        Some(&grant.observation),
                        UsbmuxdRequest::ReadPairRecord {
                            udid: grant.observation.udid.clone(),
                        },
                        &self.fence,
                    )
                    .await?;
                self.ensure_current()?;
                UsbmuxdReply::Value(value)
            }
            UsbmuxdRequest::ReadBuid => {
                let value = self
                    .backend
                    .value(None, UsbmuxdRequest::ReadBuid, &self.fence)
                    .await?;
                self.ensure_current()?;
                UsbmuxdReply::Value(value)
            }
        };
        Ok(reply)
    }
}
impl UsbmuxdBroker for UsbmuxdAuthority {
    fn request(&self, request: UsbmuxdRequest) -> UsbmuxdFuture<'_> {
        Box::pin(async move {
            let mut activity = self.activity(&request);
            match self.execute(request).await {
                Ok(UsbmuxdReply::Connected(stream)) => {
                    if let (Some(sink), Some(device)) = (&activity.sink, activity.value.device_id) {
                        sink.opened(device);
                    }
                    Ok(UsbmuxdReply::Connected(Box::new(
                        crate::monitor::MeasuredStream {
                            inner: stream,
                            activity,
                            fence: self.fence.clone(),
                        },
                    )))
                }
                Ok(reply) => Ok(reply),
                Err(error) => {
                    self.denied.fetch_add(1, Ordering::Relaxed);
                    activity.value.verdict = if self.fence.ensure_open().is_err() {
                        firemage_hardware_types::HardwareVerdict::Revoked
                    } else {
                        firemage_hardware_types::HardwareVerdict::Denied
                    };
                    Err(error)
                }
            }
        })
    }
    fn denied(&self) {
        use firemage_hardware_types::{HardwareMethod, HardwareOperation, HardwareVerdict};
        self.denied.fetch_add(1, Ordering::Relaxed);
        let mut activity = crate::monitor::Activity::new(
            self.sink.clone(),
            HardwareMethod::Usbmuxd,
            HardwareOperation::Denied,
            None,
            None,
        );
        activity.value.verdict = HardwareVerdict::Denied;
    }
}
