use super::super::{
    AdapterScope, BluetoothAuthority, BluetoothInventory, BluetoothObservation,
    HostBluetoothBackend,
};
use anyhow::{Result, ensure};
use firemage_hardware_bluetooth::BluetoothObjectKind as Kind;
use std::{
    sync::{Arc, Mutex, RwLock, Weak},
    time::Duration,
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

pub struct BluetoothWatcher {
    pub inventory: Arc<RwLock<BluetoothInventory>>,
    pub(super) backend: RwLock<Option<Arc<HostBluetoothBackend>>>,
    pub(super) unavailable: RwLock<&'static str>,
    authorities: Mutex<Vec<Weak<BluetoothAuthority>>>,
    changed: tokio::sync::watch::Sender<u64>,
    pub(super) cancel: CancellationToken,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
}
impl BluetoothWatcher {
    pub fn start(
        endpoint: firemage_unix_tunnel::HostEndpoint,
        scope: AdapterScope,
    ) -> Result<Arc<Self>> {
        endpoint.ensure_valid()?;
        scope.ensure_valid()?;
        let (changed, _) = tokio::sync::watch::channel(0);
        let watcher = Arc::new(Self {
            inventory: Default::default(),
            backend: Default::default(),
            unavailable: RwLock::new("Bluetooth is connecting to the host bus."),
            authorities: Default::default(),
            changed,
            cancel: CancellationToken::new(),
            task: Default::default(),
        });
        let weak = Arc::downgrade(&watcher);
        let cancel = watcher.cancel.clone();
        let task = tokio::spawn(async move {
            let mut failing: Option<String> = None;
            loop {
                let Some(watcher) = weak.upgrade() else {
                    return;
                };
                let result = {
                    let operation = watcher.watch(&endpoint, &scope);
                    tokio::pin!(operation);
                    let mut lifetime = tokio::time::interval(Duration::from_secs(1));
                    loop {
                        tokio::select! {
                            result=&mut operation=>break result,
                            _=watcher.cancel.cancelled()=>break Ok(()),
                            _=lifetime.tick()=>{if weak.strong_count()==1{watcher.cancel.cancel();}},
                        }
                    }
                };
                match result {
                    Ok(()) => failing = None,
                    Err(error) => {
                        let text = format!("{error:#}");
                        if failing.as_deref() != Some(text.as_str()) {
                            tracing::warn!(error = %text, "bluetooth watcher failed");
                        }
                        failing = Some(text);
                    }
                }
                watcher.clear();
                drop(watcher);
                tokio::select! {_ = cancel.cancelled()=>return,_=tokio::time::sleep(Duration::from_secs(2))=>{}}
            }
        });
        *watcher.task.lock().unwrap() = Some(task);
        Ok(watcher)
    }
    #[cfg(test)]
    pub(in crate::bluetooth) fn fixture(backend: Arc<HostBluetoothBackend>) -> Self {
        Self {
            inventory: backend.inventory.clone(),
            backend: RwLock::new(Some(backend)),
            unavailable: RwLock::new("fixture"),
            authorities: Default::default(),
            changed: tokio::sync::watch::channel(0).0,
            cancel: CancellationToken::new(),
            task: Default::default(),
        }
    }
    pub fn is_busy(&self, identity: &firemage_hardware_types::HardwareIdentity) -> bool {
        let Some(backend) = self.backend() else {
            return false;
        };
        let target = {
            let inventory = self.inventory.read().unwrap();
            inventory
                .devices()
                .into_iter()
                .find(|observation| &observation.identity == identity)
                .and_then(|observation| {
                    super::super::BluetoothTarget::resolve(&inventory, &observation.path).ok()
                })
        };
        target.is_some_and(|target| {
            super::super::BluetoothBackend::visibility(backend.as_ref(), Uuid::nil(), &target).busy
        })
    }
    pub fn backend(&self) -> Option<Arc<HostBluetoothBackend>> {
        self.backend.read().unwrap().clone()
    }
    pub fn unavailable_reason(&self) -> Option<&'static str> {
        self.backend()
            .is_none()
            .then(|| *self.unavailable.read().unwrap())
    }
    pub fn changes(&self) -> tokio::sync::watch::Receiver<u64> {
        self.changed.subscribe()
    }
    pub fn observations(&self) -> Vec<BluetoothObservation> {
        self.inventory.read().unwrap().devices()
    }
    /// Adapters in use while BlueZ is reachable; raw USB conflict checks fail closed otherwise.
    pub fn adapter_addresses(&self) -> Result<Vec<String>> {
        ensure!(self.backend().is_some(), "Bluetooth backend unavailable");
        Ok(self.inventory.read().unwrap().adapters())
    }
    pub fn register(&self, authority: &Arc<BluetoothAuthority>) -> Result<()> {
        let mut authorities = self.authorities.lock().unwrap();
        authorities.retain(|item| item.strong_count() > 0);
        authorities.push(Arc::downgrade(authority));
        authority.ensure_current()
    }
    pub async fn discover(&self, id: Uuid) -> Result<()> {
        ensure!(!id.is_nil(), "invalid Bluetooth discovery ID");
        let backend = self
            .backend()
            .ok_or_else(|| anyhow::anyhow!("Bluetooth backend unavailable"))?;
        let adapters: Vec<_> = {
            let inventory = self.inventory.read().unwrap();
            let addresses = inventory.adapters();
            inventory
                .objects
                .iter()
                .filter(|(_, object)| {
                    object.kind == Kind::Adapter
                        && addresses.iter().any(|address| {
                            object.string("Address").is_ok_and(|value| value == address)
                        })
                })
                .map(|(path, _)| path.clone())
                .collect()
        };
        ensure!(
            !adapters.is_empty(),
            "configured Bluetooth adapter unavailable"
        );
        backend.discover(id, &adapters).await
    }
    pub async fn cancel_discovery(&self, id: Uuid) {
        if let Some(backend) = self.backend() {
            let _ = super::super::BluetoothBackend::release(backend.as_ref(), id).await;
        }
    }
    pub async fn shutdown(&self) {
        self.cancel.cancel();
        self.clear();
        let task = self.task.lock().unwrap().take();
        if let Some(task) = task {
            let _ = task.await;
        }
    }
    fn clear(&self) {
        if let Some(backend) = self.backend.write().unwrap().take() {
            backend.revoke();
        }
        self.inventory.write().unwrap().clear();
        self.notify();
    }
    pub(super) fn deliver_notification(
        &self,
        target: &super::super::BluetoothTarget,
        value: &[u8],
        eligible: impl Fn(Uuid) -> bool,
    ) {
        let mut authorities = self.authorities.lock().unwrap();
        authorities.retain(|weak| {
            if let Some(authority) = weak.upgrade() {
                if eligible(authority.id) && authority.notification(target, value).is_err() {
                    authority.revoke();
                }
                true
            } else {
                false
            }
        });
    }
    pub(super) fn notify(&self) {
        self.notify_advertisement(None);
    }
    pub(super) fn notify_advertisement(&self, path: Option<&str>) {
        let mut authorities = self.authorities.lock().unwrap();
        authorities.retain(|weak| {
            if let Some(authority) = weak.upgrade() {
                if authority.changed_advertisement(path).is_err() {
                    authority.revoke();
                }
                true
            } else {
                false
            }
        });
        self.changed
            .send_modify(|version| *version = version.wrapping_add(1));
    }
}

impl Drop for BluetoothWatcher {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}
