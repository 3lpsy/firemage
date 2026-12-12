use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::{Result, ensure};
use firemage_usbip_protocol::LayoutObservation;
use tokio_util::sync::CancellationToken;

use super::{
    counters::CounterReader,
    model::{RawUsbObserver, RawUsbPhase, RawUsbWorkerStatus},
};
use crate::{
    channel::Channel,
    message::{Parent, Worker},
};

pub(super) async fn run(
    channel: Arc<Channel>,
    process: Arc<Mutex<firemage_worker_sandbox::WorkerProcess>>,
    status: Arc<Mutex<RawUsbWorkerStatus>>,
    counters: Arc<CounterReader>,
    observer: Arc<dyn RawUsbObserver>,
    cancel: CancellationToken,
) {
    let result = supervise(&channel, &process, &status, observer, &cancel).await;
    let (exit, relay) = {
        // The owned child must be killed and reaped even if supervision failed.
        let mut process = process
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _ = process.kill();
        let _ = process.wait();
        (process.try_wait().ok().flatten(), process.relay.clone())
    };
    // Publish terminal status before cancelling so callers observing `stopped()` see it.
    if let Ok(mut status) = status.lock() {
        status.counters.merge(&counters.snapshot());
        if let Err(error) = &result {
            status.fail(&error.to_string());
        } else if status.phase == RawUsbPhase::Running {
            status.phase = RawUsbPhase::Closed;
        }
    }
    cancel.cancel();
    if let Some(relay) = relay {
        relay.report_exit(exit, result.is_ok()).await;
    }
}

async fn supervise(
    channel: &Arc<Channel>,
    process: &Arc<Mutex<firemage_worker_sandbox::WorkerProcess>>,
    status: &Arc<Mutex<RawUsbWorkerStatus>>,
    observer: Arc<dyn RawUsbObserver>,
    cancel: &CancellationToken,
) -> Result<()> {
    let mut observations = tokio::task::JoinSet::<(u64, Result<LayoutObservation>)>::new();
    let mut request_id = 0u64;
    let mut tick = tokio::time::interval(Duration::from_millis(200));
    loop {
        tokio::select! {
            biased;
            _ = cancel.cancelled() => return Ok(()),
            result = observations.join_next(), if !observations.is_empty() => {
                let (request, observed) = result.ok_or_else(|| anyhow::anyhow!("pending USB observation missing"))??;
                tokio::time::timeout(Duration::from_secs(1), channel.send(&Parent::RawLayout { request, observed: observed? }, None)).await??;
            }
            message = channel.receive::<Worker>() => {
                let (message, fd) = message?;
                ensure!(fd.is_none(), "raw USB worker returned a descriptor");
                match message {
                    Worker::RawObserve { request } => {
                        ensure!(observations.is_empty() && request_id.checked_add(1) == Some(request), "invalid raw USB observation request");
                        request_id = request;
                        let observer = observer.clone();
                        observations.spawn(async move {
                            (request, async { tokio::time::timeout(Duration::from_secs(3), observer.observe()).await? }.await)
                        });
                    }
                    Worker::RawClosed { status: mut update } => {
                        update.ensure_valid()?;
                        ensure!(update.phase != RawUsbPhase::Running, "invalid raw USB terminal phase");
                        let mut status = status.lock().map_err(|_| anyhow::anyhow!("USB worker status unavailable"))?;
                        update.counters.merge(&status.counters);
                        *status = update;
                        return Ok(());
                    }
                    _ => anyhow::bail!("invalid raw USB worker message"),
                }
            }
            _ = tick.tick() => {
                ensure!(process.lock().map_err(|_| anyhow::anyhow!("USB worker process unavailable"))?.try_wait()?.is_none(), "raw USB worker exited unexpectedly");
            }
        }
    }
}
