use super::{HostUsbmuxdBackend, UsbmuxdAuthority, UsbmuxdInventory};
use anyhow::{Result, ensure};
use firemage_hardware_usbmuxd::{Frame, MAX_REPLY, UsbmuxdRequest};
use std::{
    sync::{Arc, Mutex, RwLock, Weak},
    time::Duration,
};
use tokio_util::sync::CancellationToken;

pub struct UsbmuxdWatcher {
    pub inventory: Arc<RwLock<UsbmuxdInventory>>,
    backend: RwLock<Option<Arc<HostUsbmuxdBackend>>>,
    last_error: RwLock<Option<String>>,
    authorities: Mutex<Vec<Weak<UsbmuxdAuthority>>>,
    changed: tokio::sync::watch::Sender<u64>,
    cancel: CancellationToken,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
}
impl UsbmuxdWatcher {
    pub fn start(endpoint: firemage_unix_tunnel::HostEndpoint) -> Result<Arc<Self>> {
        endpoint.ensure_valid()?;
        let (changed, _) = tokio::sync::watch::channel(0);
        let watcher = Arc::new(Self {
            inventory: Default::default(),
            backend: Default::default(),
            last_error: Default::default(),
            authorities: Default::default(),
            changed,
            cancel: CancellationToken::new(),
            task: Default::default(),
        });
        let weak = Arc::downgrade(&watcher);
        let cancel = watcher.cancel.clone();
        let task = tokio::spawn(async move {
            loop {
                let Some(watcher) = weak.upgrade() else {
                    return;
                };
                let result = {
                    let operation = watcher.watch(&endpoint);
                    tokio::pin!(operation);
                    let mut lifetime = tokio::time::interval(Duration::from_secs(1));
                    loop {
                        tokio::select! {
                            result=&mut operation=>break result,
                            _=watcher.cancel.cancelled()=>break Ok(()),
                            _=lifetime.tick()=>{
                                if weak.strong_count()==1{watcher.cancel.cancel();}
                                if watcher.backend().is_some_and(|backend|!backend.is_current_endpoint()) {break Err(anyhow::anyhow!("usbmuxd socket epoch changed"));}
                            },
                        }
                    }
                };
                watcher.clear();
                if let Err(error) = result {
                    let text = format!("{error:#}");
                    let Ok(mut last) = watcher.last_error.write() else {
                        watcher.cancel.cancel();
                        return;
                    };
                    if last.as_deref() != Some(text.as_str()) {
                        tracing::warn!(error = %text, "usbmuxd watcher failed");
                    }
                    *last = Some(text);
                }
                drop(watcher);
                if cancel.is_cancelled() {
                    return;
                }
                tokio::select! { _ = cancel.cancelled() => return, _ = tokio::time::sleep(Duration::from_secs(2)) => {} }
            }
        });
        *watcher
            .task
            .lock()
            .map_err(|_| anyhow::anyhow!("usbmuxd watcher task unavailable"))? = Some(task);
        Ok(watcher)
    }
    pub fn backend(&self) -> Option<Arc<HostUsbmuxdBackend>> {
        self.backend.read().ok()?.clone()
    }
    /// Why the last session ended; administrator diagnostics only.
    pub fn last_error(&self) -> Option<String> {
        self.last_error.read().map_or_else(
            |_| Some("usbmuxd watcher unavailable".into()),
            |error| error.clone(),
        )
    }
    pub fn changes(&self) -> tokio::sync::watch::Receiver<u64> {
        self.changed.subscribe()
    }
    pub fn register(&self, authority: &Arc<UsbmuxdAuthority>) -> Result<()> {
        let mut authorities = self
            .authorities
            .lock()
            .map_err(|_| anyhow::anyhow!("usbmuxd authority registry unavailable"))?;
        authorities.retain(|authority| authority.strong_count() > 0);
        authorities.push(Arc::downgrade(authority));
        authority.ensure_current()
    }
    pub async fn shutdown(&self) {
        self.cancel.cancel();
        self.clear();
        let task = self
            .task
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(task) = task {
            let _ = task.await;
        }
    }
    fn active_authorities(&self) -> Option<std::sync::MutexGuard<'_, Vec<Weak<UsbmuxdAuthority>>>> {
        match self.authorities.lock() {
            Ok(authorities) => Some(authorities),
            Err(error) => {
                for authority in error
                    .into_inner()
                    .drain(..)
                    .filter_map(|weak| weak.upgrade())
                {
                    authority.revoke();
                }
                None
            }
        }
    }
    fn clear(&self) {
        if let Ok(mut inventory) = self.inventory.write() {
            inventory.clear();
        };
        if let Some(backend) = self
            .backend
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        {
            backend.revoke();
        }
        self.notify();
    }
    fn notify(&self) {
        let Some(mut authorities) = self.active_authorities() else {
            return;
        };
        authorities.retain(|authority| {
            if let Some(authority) = authority.upgrade() {
                let _ = authority.ensure_current();
                true
            } else {
                false
            }
        });
        self.changed
            .send_modify(|version| *version = version.wrapping_add(1));
    }
    async fn watch(&self, endpoint: &firemage_unix_tunnel::HostEndpoint) -> Result<()> {
        let socket = super::socket::SocketIdentity::capture(&endpoint.path)?;
        let mut stream = firemage_unix_tunnel::connect_endpoint(endpoint, &self.cancel).await?;
        let epoch_cancel = self.cancel.child_token();
        let backend = Arc::new(HostUsbmuxdBackend::new(
            endpoint.clone(),
            &stream,
            socket,
            epoch_cancel.clone(),
        )?);
        let handshake = async {
            Frame {
                tag: 1,
                value: UsbmuxdRequest::Listen.value(),
            }
            .write(&mut stream)
            .await?;
            let response = Frame::read(&mut stream, MAX_REPLY).await?;
            ensure!(
                response.tag == 1
                    && response.value.get("MessageType")?.string()? == "Result"
                    && response.value.get("Number")?.integer()? == 0,
                "usbmuxd observation unavailable"
            );
            anyhow::Ok(())
        };
        tokio::time::timeout(Duration::from_secs(5), handshake).await??;
        self.inventory
            .write()
            .map_err(|_| anyhow::anyhow!("usbmuxd inventory unavailable"))?
            .begin();
        *self
            .backend
            .write()
            .map_err(|_| anyhow::anyhow!("usbmuxd backend unavailable"))? = Some(backend);
        *self
            .last_error
            .write()
            .map_err(|_| anyhow::anyhow!("usbmuxd watcher status unavailable"))? = None;
        self.notify();
        let result = loop {
            let next = tokio::select! { biased; _ = self.cancel.cancelled() => break Ok(()), value = Frame::read(&mut stream, MAX_REPLY) => value };
            match next {
                Ok(frame) => {
                    if let Err(error) = self
                        .inventory
                        .write()
                        .map_err(|_| anyhow::anyhow!("usbmuxd inventory unavailable"))?
                        .apply(&frame.value)
                    {
                        break Err(error);
                    }
                    self.notify();
                }
                Err(error) => break Err(error),
            }
        };
        epoch_cancel.cancel();
        result
    }
}
impl Drop for UsbmuxdWatcher {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}
