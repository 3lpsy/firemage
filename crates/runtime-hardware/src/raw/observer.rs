use anyhow::{Result, ensure};
use firemage_hardware_usbip::{DeviceKey, UsbHost};
use firemage_hardware_worker::{RawUsbObserver, UsbfsObserver};
use firemage_usbfs_adapter::UsbfsLayout;
use std::{
    future::Future,
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

pub(super) struct Observer {
    pub host: Arc<UsbHost>,
    pub key: DeviceKey,
    pub alive: Arc<AtomicBool>,
}

impl Observer {
    async fn snapshot(&self) -> Result<UsbfsLayout> {
        ensure!(
            self.alive.load(Ordering::Acquire),
            "raw USB lease was revoked"
        );
        let host = self.host.clone();
        let key = self.key.clone();
        let alive = self.alive.clone();
        let observed = firemage_runtime_host::spawn_blocking_operation(move || {
            ensure!(alive.load(Ordering::Acquire), "raw USB lease was revoked");
            let observed = host.observe_usbfs_layout(&key)?;
            ensure!(alive.load(Ordering::Acquire), "raw USB lease was revoked");
            Ok(observed)
        })
        .await?;
        ensure!(
            self.alive.load(Ordering::Acquire),
            "raw USB lease was revoked"
        );
        observed
    }
}

impl RawUsbObserver for Observer {
    fn observe(
        &self,
    ) -> Pin<Box<dyn Future<Output = Result<firemage_usbip_protocol::LayoutObservation>> + Send + '_>>
    {
        Box::pin(async { Ok(self.snapshot().await?.observed) })
    }
}

impl UsbfsObserver for Observer {
    fn observe(&self) -> Pin<Box<dyn Future<Output = Result<UsbfsLayout>> + Send + '_>> {
        Box::pin(self.snapshot())
    }
}
