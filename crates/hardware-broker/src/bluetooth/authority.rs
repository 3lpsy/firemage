use super::{BluetoothBackend, BluetoothInventory, BluetoothObservation, graph};
use crate::HardwareFence;
use anyhow::{Result, ensure};
use firemage_hardware_bluetooth::{
    BluetoothEvent, BluetoothObject, BluetoothObjectKind as Kind, BluetoothReply, BluetoothRequest,
};
use firemage_hardware_types::HardwareAccess;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, RwLock},
};
use tokio::sync::mpsc;
use uuid::Uuid;

#[derive(Clone)]
pub struct BluetoothGrant {
    pub device_id: Uuid,
    pub observation: BluetoothObservation,
    pub access: HardwareAccess,
}
pub struct BluetoothAuthority {
    pub(super) id: Uuid,
    pub(super) sink: Option<Arc<dyn crate::HardwareSink>>,
    pub(super) grants: Vec<BluetoothGrant>,
    pub(super) inventory: Arc<RwLock<BluetoothInventory>>,
    pub(super) backend: Arc<dyn BluetoothBackend>,
    pub(super) fence: HardwareFence,
    pub(super) previous: Mutex<BTreeMap<String, BluetoothObject>>,
    pub(super) filters: Mutex<BTreeMap<String, firemage_hardware_bluetooth::DiscoveryFilter>>,
    pub(super) events: Mutex<Option<mpsc::Sender<BluetoothEvent>>>,
}
impl BluetoothAuthority {
    pub fn new(
        grants: Vec<BluetoothGrant>,
        inventory: Arc<RwLock<BluetoothInventory>>,
        backend: Arc<dyn BluetoothBackend>,
    ) -> Result<Self> {
        ensure!(
            !grants.is_empty() && grants.len() <= 16,
            "invalid Bluetooth grant count"
        );
        let mut devices = std::collections::BTreeSet::new();
        for grant in &grants {
            ensure!(
                !grant.device_id.is_nil()
                    && devices.insert(grant.device_id)
                    && matches!(
                        grant.access,
                        HardwareAccess::Observe | HardwareAccess::Device
                    ),
                "invalid Bluetooth authorization"
            );
            inventory
                .read()
                .map_err(|_| anyhow::anyhow!("Bluetooth inventory unavailable"))?
                .ensure_current(&grant.observation)?;
        }
        Ok(Self {
            id: Uuid::new_v4(),
            sink: None,
            grants,
            inventory,
            backend,
            fence: HardwareFence::default(),
            previous: Mutex::default(),
            filters: Mutex::default(),
            events: Mutex::default(),
        })
    }
    pub fn with_sink(mut self, sink: Arc<dyn crate::HardwareSink>) -> Self {
        self.sink = Some(sink);
        self
    }
    pub fn fence(&self) -> HardwareFence {
        self.fence.clone()
    }
    pub fn events(&self) -> Result<mpsc::Receiver<BluetoothEvent>> {
        let mut slot = self
            .events
            .lock()
            .map_err(|_| anyhow::anyhow!("Bluetooth event stream unavailable"))?;
        ensure!(slot.is_none(), "Bluetooth events already subscribed");
        let (send, receive) = mpsc::channel(128);
        *slot = Some(send);
        Ok(receive)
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
            .iter()
            .any(|grant| inventory.ensure_current(&grant.observation).is_err())
        {
            drop(inventory);
            self.revoke();
            anyhow::bail!("Bluetooth authorization expired");
        }
        Ok(())
    }
    pub fn revoke(&self) {
        self.fence.revoke();
        self.events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
    }
    pub async fn shutdown(&self) {
        self.revoke();
        let _ = self.backend.release(self.id).await;
    }
    pub async fn renew(&self) -> Result<()> {
        self.ensure_current()?;
        self.backend.renew(self.id).await
    }
    pub(super) async fn execute(&self, request: BluetoothRequest) -> Result<BluetoothReply> {
        self.ensure_current()?;
        let (_, handles) = graph::graph(
            &*self
                .inventory
                .read()
                .map_err(|_| anyhow::anyhow!("Bluetooth inventory unavailable"))?,
            &self.grants,
        )?;
        let handle = match &request {
            BluetoothRequest::Objects => return Ok(BluetoothReply::Objects(self.visible()?)),
            BluetoothRequest::Discover { adapter, .. }
            | BluetoothRequest::SetDiscoveryFilter { adapter, .. } => adapter,
            BluetoothRequest::Connect { device } | BluetoothRequest::Disconnect { device } => {
                device
            }
            BluetoothRequest::Read { object, .. }
            | BluetoothRequest::Write { object, .. }
            | BluetoothRequest::Notify { object, .. } => object,
        };
        let target = handles
            .get(handle)
            .ok_or_else(|| anyhow::anyhow!("Bluetooth object unavailable"))?;
        match &request {
            BluetoothRequest::Discover { .. } => ensure!(
                target.kind == Kind::Adapter,
                "Bluetooth adapter unavailable"
            ),
            BluetoothRequest::SetDiscoveryFilter { filter, .. } => {
                ensure!(
                    target.kind == Kind::Adapter,
                    "Bluetooth adapter unavailable"
                );
                filter.ensure_valid()?;
            }
            BluetoothRequest::Connect { .. } | BluetoothRequest::Disconnect { .. } => ensure!(
                target.kind == Kind::Device && target.access == HardwareAccess::Device,
                "Bluetooth control denied"
            ),
            BluetoothRequest::Read { .. } | BluetoothRequest::Write { .. } => ensure!(
                matches!(target.kind, Kind::Characteristic | Kind::Descriptor)
                    && target.access == HardwareAccess::Device,
                "Bluetooth GATT denied"
            ),
            BluetoothRequest::Notify { .. } => ensure!(
                target.kind == Kind::Characteristic && target.access == HardwareAccess::Device,
                "Bluetooth notifications denied"
            ),
            BluetoothRequest::Objects => return Ok(BluetoothReply::Objects(self.visible()?)),
        }
        if let BluetoothRequest::Write { value, .. } = &request {
            ensure!(value.len() <= 65536, "GATT value exceeds limit");
        }
        let filter = if let BluetoothRequest::SetDiscoveryFilter { filter, .. } = &request {
            Some(filter.clone())
        } else {
            None
        };
        let reply = self
            .backend
            .execute(self.id, &target.target, request, &self.fence)
            .await?;
        if let Some(filter) = filter {
            self.filters
                .lock()
                .map_err(|_| anyhow::anyhow!("Bluetooth discovery filters unavailable"))?
                .insert(target.host.clone(), filter);
            self.changed()?;
        }
        self.changed()?;
        self.ensure_current()?;
        if let BluetoothReply::Bytes(value) = &reply {
            ensure!(value.len() <= 65536, "GATT reply exceeds limit");
        }
        Ok(reply)
    }
}
impl Drop for BluetoothAuthority {
    fn drop(&mut self) {
        self.revoke();
    }
}
