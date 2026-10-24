use super::{observer::Observer, state::Active};
use crate::Runtime;
use anyhow::{Context, Result};
use firemage_hardware_usbip::{ObservedDevice, UsbHost};
use firemage_hardware_worker::{RawUsbWorkerConfig, UsbfsWorkerConfig};
use std::{os::unix::net::UnixStream, sync::Arc};

impl Runtime {
    pub(super) async fn start_raw_workers(
        &self,
        active: &mut Active,
        device: ObservedDevice,
        host: Arc<UsbHost>,
        guest: tokio::net::UnixStream,
        observed: firemage_usbfs_adapter::UsbfsLayout,
    ) -> Result<()> {
        let (adapter_wire, relay) = UnixStream::pair()?;
        let device_fd = active
            .owner
            .prepared
            .lock()
            .expect("USB host device")
            .take_device()?;
        let config = self
            .config
            .hardware
            .as_ref()
            .context("hardware configuration disappeared")?;
        let observer = Arc::new(Observer {
            host,
            key: device.key.clone(),
            alive: active.alive.clone(),
        });
        active.adapter = Some(
            firemage_hardware_worker::spawn_usbfs(
                UsbfsWorkerConfig {
                    uid: config.uid,
                    gid: config.gid,
                    generation: active.generation,
                    cgroup_procs: Some(
                        active
                            .owner
                            .group
                            .as_ref()
                            .expect("raw worker group")
                            .procs(),
                    ),
                    initial: firemage_usbfs_adapter::Initial {
                        devid: device.key.devid(),
                        descriptors: device.descriptors.clone(),
                        observed: observed.observed.clone(),
                    },
                },
                device_fd,
                adapter_wire.into(),
                observer.clone(),
                active.cancel.clone(),
            )
            .await?,
        );
        watch_stop(
            active,
            active.adapter.as_ref().expect("USBFS adapter").stopped(),
        );
        active.worker = Some(
            firemage_hardware_worker::spawn_raw_usb(
                RawUsbWorkerConfig {
                    uid: config.uid,
                    gid: config.gid,
                    generation: active.generation,
                    cgroup_procs: Some(
                        active
                            .owner
                            .group
                            .as_ref()
                            .expect("raw worker group")
                            .procs(),
                    ),
                    devid: device.key.devid(),
                    descriptors: device.descriptors,
                    observed: observed.observed,
                },
                relay.into(),
                guest.into_std()?.into(),
                observer,
                active.cancel.clone(),
            )
            .await?,
        );
        watch_stop(active, active.worker.as_ref().expect("raw relay").stopped());
        anyhow::ensure!(
            !active.cancel.is_cancelled(),
            "raw USB worker pair stopped during initialization"
        );
        Ok(())
    }
}

fn watch_stop(active: &Active, stopped: impl std::future::Future<Output = ()> + Send + 'static) {
    let alive = active.alive.clone();
    let pair = active.cancel.clone();
    let group = active
        .owner
        .group
        .as_ref()
        .expect("raw worker group")
        .clone();
    supervise_pair(stopped, pair, alive, move || {
        let _ = group.revoke();
    });
}

pub(super) fn supervise_pair(
    stopped: impl std::future::Future<Output = ()> + Send + 'static,
    pair: tokio_util::sync::CancellationToken,
    alive: Arc<std::sync::atomic::AtomicBool>,
    fence: impl FnOnce() + Send + 'static,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        tokio::select! {
            _ = stopped => {},
            _ = pair.cancelled() => {},
        }
        alive.store(false, std::sync::atomic::Ordering::Release);
        pair.cancel();
        fence();
    })
}
