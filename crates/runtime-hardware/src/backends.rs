use super::state::Backends;
use crate::HardwareBroker;
use firemage_hardware_broker::{
    bluetooth::{AdapterScope, BluetoothWatcher},
    usbmuxd::UsbmuxdWatcher,
};
use firemage_wire::{
    HardwareCapability, HardwareIdentity, HardwareLifetime, HardwareMethod, HardwareObservation,
    HardwareState,
};
use std::{sync::atomic::Ordering, time::Duration};

impl HardwareBroker<'_> {
    pub(super) async fn hardware_backends(&self) -> anyhow::Result<&Backends> {
        let first = self.hardware.backends.get().is_none();
        let backends = self
            .hardware
            .backends
            .get_or_try_init(|| async {
                let Some(config) = &self.host.config().hardware else {
                    return anyhow::Ok(Backends {
                        usbmuxd: None,
                        bluetooth: None,
                    });
                };
                config.ensure_valid()?;
                let reserved = self.host.config().reserved_peers();
                let usbmuxd = config
                    .usbmuxd_endpoint(&reserved)
                    .map(UsbmuxdWatcher::start)
                    .transpose()?;
                let bluetooth = config
                    .bluetooth_endpoint(&reserved)
                    .map(|endpoint| {
                        let adapters = config.bluetooth.as_ref().and_then(|b| b.adapters.clone());
                        BluetoothWatcher::start(endpoint, AdapterScope::from(adapters))
                    })
                    .transpose()?;
                Ok(Backends { usbmuxd, bluetooth })
            })
            .await?;
        if first && self.host.config().hardware.is_some() {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
            while tokio::time::Instant::now() < deadline {
                if backends
                    .usbmuxd
                    .as_ref()
                    .is_none_or(|backend| backend.backend().is_some())
                    && backends
                        .bluetooth
                        .as_ref()
                        .is_none_or(|backend| backend.backend().is_some())
                {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
        Ok(backends)
    }

    pub(super) async fn hardware_observations(&self) -> anyhow::Result<Vec<HardwareObservation>> {
        let backends = self.hardware_backends().await?;
        let mut observations = Vec::new();
        if let Some(usbmuxd) = &backends.usbmuxd {
            observations.extend(
                usbmuxd
                    .inventory
                    .read()
                    .map_err(|_| anyhow::anyhow!("usbmuxd inventory unavailable"))?
                    .devices()
                    .into_iter()
                    .map(|device| HardwareObservation {
                        id: device.id,
                        revision: 1,
                        identity: HardwareIdentity::Usbmuxd { udid: device.udid },
                        name: "USB device (usbmuxd)".into(),
                        lifetime: HardwareLifetime::Durable,
                    }),
            );
        }
        if let Some(bluetooth) = &backends.bluetooth {
            observations.extend(bluetooth.observations().into_iter().map(|device| {
                let mut view = device.view();
                view.name = view
                    .name
                    .chars()
                    .filter(|character| !character.is_control())
                    .take(128)
                    .collect();
                view
            }));
        }
        observations.extend(self.raw_observations().await.unwrap_or_default());
        anyhow::ensure!(
            observations.len() <= 512,
            "hardware inventory capacity exceeded"
        );
        observations.sort_by_key(|item| item.id);
        Ok(observations)
    }

    /// Backend states for everyone; `admin` adds each socket backend's host identity.
    pub(super) async fn hardware_capabilities(
        &self,
        admin: bool,
    ) -> anyhow::Result<Vec<HardwareCapability>> {
        let backends = self.hardware_backends().await?;
        let mut capabilities: Vec<_> = [
            (
                HardwareMethod::Usbmuxd,
                backends.usbmuxd.is_some(),
                backends
                    .usbmuxd
                    .as_ref()
                    .is_some_and(|item| item.backend().is_some()),
                None,
            ),
            (
                HardwareMethod::Bluetooth,
                backends.bluetooth.is_some(),
                backends
                    .bluetooth
                    .as_ref()
                    .is_some_and(|item| item.backend().is_some()),
                backends
                    .bluetooth
                    .as_ref()
                    .and_then(|item| item.unavailable_reason()),
            ),
        ]
        .into_iter()
        .map(|(method, enabled, present, reason)| HardwareCapability {
            method,
            state: if !enabled {
                HardwareState::Disabled
            } else if present {
                HardwareState::Present
            } else {
                HardwareState::Unavailable
            },
            reason: if !enabled {
                Some("Enable this backend in host configuration.".into())
            } else if !present {
                Some(
                    reason
                        .unwrap_or("The configured host backend is unavailable.")
                        .into(),
                )
            } else {
                None
            },
            host: admin
                .then(|| self.hardware_host_endpoint(backends, method))
                .flatten(),
        })
        .collect();
        capabilities.insert(0, self.raw_host_capability().await);
        Ok(capabilities)
    }

    pub async fn activate_hardware(&self) -> anyhow::Result<()> {
        if self.host.config().hardware.is_none() {
            return Ok(());
        }
        anyhow::ensure!(
            !self.hardware.cancel.is_cancelled(),
            "hardware runtime is shut down"
        );
        self.hardware.enabled.store(true, Ordering::Release);
        self.recover_raw_usb().await?;
        self.hardware_backends().await?;
        let mut task = self.hardware.task.lock().await;
        if task.is_none() {
            let (host, hardware) = (self.host.owned(), self.hardware.clone());
            *task = Some(tokio::spawn(async move {
                let runtime = HardwareBroker::new(&*host, &hardware);
                loop {
                    tokio::select! {
                        _ = runtime.hardware.cancel.cancelled() => break,
                        _ = tokio::time::sleep(Duration::from_secs(1)) => runtime.reconcile_hardware_all().await,
                    }
                }
            }));
        }
        Ok(())
    }

    pub async fn shutdown_hardware(&self) {
        self.hardware.enabled.store(false, Ordering::Release);
        self.hardware.cancel.cancel();
        if let Some(task) = self.hardware.task.lock().await.take() {
            let _ = task.await;
        }
        let mut ids = self
            .hardware
            .sessions
            .lock()
            .await
            .keys()
            .cloned()
            .collect::<Vec<_>>();
        ids.extend(
            self.hardware
                .raw
                .active
                .lock()
                .await
                .keys()
                .map(|(vm, _)| vm.clone()),
        );
        ids.sort();
        ids.dedup();
        for id in ids {
            let _ = self.stop_hardware_vm(&id).await;
        }
        if let Some(backends) = self.hardware.backends.get() {
            if let Some(usbmuxd) = &backends.usbmuxd {
                usbmuxd.shutdown().await;
            }
            if let Some(bluetooth) = &backends.bluetooth {
                bluetooth.shutdown().await;
            }
        }
    }
}
