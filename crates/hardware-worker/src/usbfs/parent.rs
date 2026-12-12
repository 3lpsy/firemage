use std::{
    os::{
        fd::{AsRawFd, OwnedFd},
        unix::net::{UnixDatagram, UnixStream},
    },
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::{Result, ensure};
use firemage_usbip_protocol::{DescriptorLayout, DeviceSession};
use tokio_util::sync::CancellationToken;

use super::{
    model::{UsbfsObserver, UsbfsWorkerConfig, UsbfsWorkerStatus},
    observation,
    process::{Process, ProcessGuard},
};
use crate::{RawUsbPhase, channel::Channel};

pub struct UsbfsWorker {
    process: ProcessGuard,
    status: Arc<Mutex<UsbfsWorkerStatus>>,
    cancel: CancellationToken,
}

impl UsbfsWorker {
    pub fn id(&self) -> u32 {
        self.process.0.id()
    }

    pub fn status(&self) -> UsbfsWorkerStatus {
        match self.status.lock() {
            Ok(status) => status.clone(),
            Err(_) => {
                self.revoke();
                let mut status = UsbfsWorkerStatus::default();
                status.fail("USB worker status unavailable");
                status
            }
        }
    }

    /// Observe terminal failure or revocation when coupling this worker to another transport.
    pub fn stopped(&self) -> impl std::future::Future<Output = ()> + Send + 'static + use<> {
        self.cancel.clone().cancelled_owned()
    }

    pub fn is_running(&self) -> bool {
        !self.cancel.is_cancelled()
            && self
                .status
                .lock()
                .is_ok_and(|status| status.phase == RawUsbPhase::Running)
    }

    /// Signals the owned child immediately; device restoration still requires an empty lease cgroup.
    pub fn revoke(&self) {
        self.cancel.cancel();
        self.process.0.kill();
    }

    pub async fn shutdown(&self) -> Result<()> {
        self.revoke();
        let result = self.process.0.wait(Duration::from_secs(10)).await;
        let mut status = self
            .status
            .lock()
            .map_err(|_| anyhow::anyhow!("USB worker status unavailable"))?;
        if let Err(error) = &result {
            status.fail(error);
        } else if status.phase == RawUsbPhase::Running {
            status.phase = RawUsbPhase::Closed;
        }
        result?;
        Ok(())
    }
}

impl Drop for UsbfsWorker {
    fn drop(&mut self) {
        self.revoke();
    }
}

/// The host retains hub exclusion and restoration authority; this consumes the only active device FD.
pub async fn spawn_usbfs(
    config: UsbfsWorkerConfig,
    device: OwnedFd,
    wire: OwnedFd,
    observer: Arc<dyn UsbfsObserver>,
    cancel: CancellationToken,
) -> Result<UsbfsWorker> {
    ensure!(
        config.generation > 0 && !cancel.is_cancelled(),
        "inactive USBFS generation"
    );
    DeviceSession::new(
        config.initial.devid,
        DescriptorLayout::parse(&config.initial.descriptors)?,
        &config.initial.observed,
    )?;
    super::child::ensure_device(&device)?;
    crate::usbip::worker::ensure_stream(&wire)?;
    let (parent, child) = UnixDatagram::pair()?;
    let (observations, receiver) = UnixStream::pair()?;
    observations.set_nonblocking(true)?;
    let observations = tokio::net::UnixStream::from_std(observations)?;
    let process = ProcessGuard(Process::new(firemage_worker_sandbox::launch(
        &firemage_worker_sandbox::LaunchConfig {
            uid: config.uid,
            gid: config.gid,
            program: firemage_worker_sandbox::WorkerProgram::Usbfs,
            cgroup_fd: config.cgroup_procs.as_ref().map(|file| file.as_raw_fd()),
            label: firemage_logging::WorkerLabel {
                kind: "usbfs",
                id: config.generation.to_string(),
            },
        },
        &child,
        None,
    )?)?);
    drop(child);
    let channel = Channel::new(parent)?;
    let mut serving = Box::pin(observation::serve(observations, config.initial, observer));
    tokio::select! {
        biased;
        _ = cancel.cancelled() => anyhow::bail!("USBFS attachment revoked during initialization"),
        result = &mut serving => anyhow::bail!("USBFS observer stopped during initialization: {result:?}"),
        result = process.0.exited() => anyhow::bail!("USBFS adapter exited during initialization: {result:?}"),
        result = tokio::time::timeout(Duration::from_secs(15), async {
            for (name, fd) in [("device", device.as_raw_fd()), ("wire", wire.as_raw_fd()), ("observer", receiver.as_raw_fd())] {
                channel.send(&name, Some(fd)).await?;
            }
            let (message, fd) = channel.receive::<String>().await?;
            ensure!(fd.is_none() && message == "ready", "invalid USBFS readiness");
            anyhow::Ok(())
        }) => { result??; }
    }
    // Remove every parent duplicate and the descriptor-passing endpoint before returning authority.
    drop((device, wire, receiver, channel));
    let status = Arc::new(Mutex::new(UsbfsWorkerStatus::default()));
    let cancel = cancel.child_token();
    let owned = process.0.clone();
    let stopped = cancel.clone();
    let progress = status.clone();
    tokio::spawn(async move {
        let result = tokio::select! {
            biased;
            _ = stopped.cancelled() => Ok(()),
            result = serving => result,
            result = owned.exited() => {
                owned.report_exit(result.as_ref().ok().copied()).await;
                result.and_then(|exit| {
                    ensure!(exit.success(), "USBFS adapter exited: {exit}");
                    Ok(())
                })
            }
        };
        stopped.cancel();
        owned.kill();
        let Ok(mut status) = progress.lock() else {
            return;
        };
        if let Err(error) = result {
            status.fail(error);
        } else if status.phase == RawUsbPhase::Running {
            status.phase = RawUsbPhase::Closed;
        }
    });
    Ok(UsbfsWorker {
        process,
        status,
        cancel,
    })
}
