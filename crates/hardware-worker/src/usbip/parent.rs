use std::{
    os::{
        fd::{AsRawFd, OwnedFd},
        unix::net::UnixDatagram,
    },
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::{Result, ensure};
use firemage_usbip_protocol::{DescriptorLayout, DeviceSession};
use tokio_util::sync::CancellationToken;

use super::{
    counters::CounterReader,
    model::{RawUsbObserver, RawUsbPhase, RawUsbWorkerConfig, RawUsbWorkerStatus},
    supervisor,
};
use crate::{
    channel::Channel,
    message::{Parent, Worker},
};

pub struct RawUsbWorker {
    process: Arc<Mutex<firemage_worker_sandbox::WorkerProcess>>,
    status: Arc<Mutex<RawUsbWorkerStatus>>,
    counters: Arc<CounterReader>,
    cancel: CancellationToken,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

impl RawUsbWorker {
    pub fn status(&self) -> RawUsbWorkerStatus {
        let Ok(mut status) = self.status.lock() else {
            self.revoke();
            let mut status = RawUsbWorkerStatus::default();
            status.fail("USB worker status unavailable");
            return status;
        };
        status.counters.merge(&self.counters.snapshot());
        status.clone()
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

    pub async fn shutdown(&self) {
        self.revoke();
        let task = self
            .task
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(task) = task {
            let _ = task.await;
        }
    }

    // Keep child ownership through kill: a reused numeric PID must never become our revocation target.
    pub fn revoke(&self) {
        self.cancel.cancel();
        let _ = self
            .process
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .kill();
    }
}

impl Drop for RawUsbWorker {
    fn drop(&mut self) {
        self.revoke();
    }
}

/// Takes exclusive ownership of two connected streams already authorized by the host device lease.
/// The observer is read-only and bound to that same lease; it must obtain fresh cached host endpoints.
pub async fn spawn_raw_usb(
    config: RawUsbWorkerConfig,
    kernel: OwnedFd,
    guest: OwnedFd,
    observer: Arc<dyn RawUsbObserver>,
    cancel: CancellationToken,
) -> Result<RawUsbWorker> {
    ensure!(
        config.generation > 0 && !cancel.is_cancelled(),
        "inactive raw USB generation"
    );
    DeviceSession::new(
        config.devid,
        DescriptorLayout::parse(&config.descriptors)?,
        &config.observed,
    )?;
    super::worker::ensure_stream(&kernel)?;
    super::worker::ensure_stream(&guest)?;
    let (descriptors, length) = crate::payload::seal_bytes(&config.descriptors)?;
    let (counters, counter_fd) = CounterReader::create()?;
    let (parent, child) = UnixDatagram::pair()?;
    let process = firemage_worker_sandbox::launch(
        &firemage_worker_sandbox::LaunchConfig {
            uid: config.uid,
            gid: config.gid,
            program: firemage_worker_sandbox::WorkerProgram::Hardware,
            cgroup_fd: config.cgroup_procs.as_ref().map(|file| file.as_raw_fd()),
            label: firemage_logging::WorkerLabel {
                kind: "raw-usb",
                id: config.generation.to_string(),
            },
        },
        &child,
        None,
    )?;
    drop(child);
    let channel = Arc::new(Channel::new(parent)?);
    tokio::select! {
        biased;
        _ = cancel.cancelled() => anyhow::bail!("raw USB attachment revoked during initialization"),
        result = tokio::time::timeout(Duration::from_secs(15), async {
            channel.send(&Parent::RawInitialize { generation: config.generation, devid: config.devid, length, observed: config.observed }, Some(descriptors.as_raw_fd())).await?;
            channel.send(&Parent::RawCounters, Some(counter_fd.as_raw_fd())).await?;
            channel.send(&Parent::RawKernel, Some(kernel.as_raw_fd())).await?;
            channel.send(&Parent::RawGuest, Some(guest.as_raw_fd())).await?;
            let (message, fd) = channel.receive::<Worker>().await?;
            ensure!(fd.is_none() && matches!(message, Worker::Ready), "invalid raw USB worker readiness");
            anyhow::Ok(())
        }) => { result??; }
    }
    // Parent duplicates would keep the kernel transport alive after a worker crash.
    drop((kernel, guest, descriptors, counter_fd));
    let process = Arc::new(Mutex::new(process));
    let status = Arc::new(Mutex::new(RawUsbWorkerStatus::default()));
    let counters = Arc::new(counters);
    let cancel = cancel.child_token();
    let task = tokio::spawn(supervisor::run(
        channel,
        process.clone(),
        status.clone(),
        counters.clone(),
        observer,
        cancel.clone(),
    ));
    Ok(RawUsbWorker {
        process,
        status,
        counters,
        cancel,
        task: Mutex::new(Some(task)),
    })
}
