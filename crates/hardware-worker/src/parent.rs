use crate::{
    channel::Channel,
    handle::{Connections, WorkerHandle},
    message::{Parent, Worker},
};
use anyhow::{Result, ensure};
use firemage_hardware_broker::HardwareFence;
use firemage_hardware_usbmuxd::UsbmuxdBroker;
use std::{
    os::unix::net::UnixDatagram,
    sync::{Arc, Mutex, atomic::AtomicU64},
    time::Duration,
};
use tokio_util::sync::CancellationToken;

/// `label` names the worker in relayed log lines; it must be unique among running workers.
pub async fn spawn_usbmuxd(
    uid: u32,
    gid: u32,
    generation: u64,
    label: &str,
    broker: Arc<dyn UsbmuxdBroker>,
    fence: HardwareFence,
) -> Result<WorkerHandle> {
    ensure!(generation > 0, "invalid hardware generation");
    let (parent, child) = UnixDatagram::pair()?;
    let mut process = firemage_worker_sandbox::launch(
        &firemage_worker_sandbox::LaunchConfig {
            uid,
            gid,
            program: firemage_worker_sandbox::WorkerProgram::Hardware,
            cgroup_fd: None,
            label: firemage_logging::WorkerLabel {
                kind: "usbmuxd",
                id: label.to_owned(),
            },
        },
        &child,
        None,
    )?;
    drop(child);
    let channel = Arc::new(Channel::new(parent)?);
    let initialized = tokio::time::timeout(Duration::from_secs(15), async {
        channel
            .send(
                &Parent::Initialize {
                    generation,
                    bluetooth_uid: None,
                },
                None,
            )
            .await?;
        let (ready, fd) = channel.receive::<Worker>().await?;
        ensure!(
            fd.is_none() && matches!(ready, Worker::Ready),
            "invalid hardware readiness"
        );
        anyhow::Ok(())
    })
    .await;
    if !matches!(initialized, Ok(Ok(()))) {
        let _ = process.kill();
        let _ = process.wait();
        process.report_exit(false).await;
        anyhow::bail!("hardware worker confinement unavailable");
    }
    let cancel = fence.cancellation();
    let connections = Connections::default();
    let task = tokio::spawn(supervise(
        channel.clone(),
        cancel.clone(),
        fence.clone(),
        connections.clone(),
        process,
        broker,
    ));
    Ok(WorkerHandle {
        channel,
        cancel,
        fence,
        connections,
        next: AtomicU64::new(0),
        task: Mutex::new(Some(task)),
    })
}

async fn supervise(
    channel: Arc<Channel>,
    cancel: CancellationToken,
    fence: HardwareFence,
    connections: Connections,
    mut process: firemage_worker_sandbox::WorkerProcess,
    broker: Arc<dyn UsbmuxdBroker>,
) {
    let mut tasks = tokio::task::JoinSet::new();
    let mut tick = tokio::time::interval(Duration::from_millis(200));
    let mut seen = std::collections::BTreeSet::new();
    let mut highest = 0u64;
    let mut is_requested = false;
    loop {
        tokio::select! {
            biased;
            _ = cancel.cancelled() => { is_requested = true; break },
            _ = tick.tick() => { if !matches!(process.try_wait(), Ok(None)) { break; } },
            Some(_) = tasks.join_next(), if !tasks.is_empty() => {},
            message = channel.receive::<Worker>() => {
                let Ok((message, None)) = message else { break; };
                let Ok(mut live) = connections.lock() else { break; };
                match message {
                    Worker::Request { connection, request, operation } => {
                        let cancellation = live.get(&connection).map(|connection| connection.cancel.clone());
                        let Some(cancellation) = cancellation else { break; };
                        if request == 0 || request <= highest.saturating_sub(16384) || !seen.insert(request) || tasks.len() >= 128 { break; }
                        highest = highest.max(request); seen.retain(|id| *id > highest.saturating_sub(16384));
                        let channel = channel.clone(); let broker = broker.clone();
                        tasks.spawn(async move { let _ = crate::dispatch::request(channel, broker, connection, request, operation, cancellation).await; });
                    }
                    Worker::Closed { connection, bytes_up, bytes_down } => {
                        if let Some(connection) = live.remove(&connection) {
                            connection.cancel.cancel(); let _ = connection.finished.send((bytes_up, bytes_down));
                        }
                    }
                    Worker::Denied { connection } => { if !live.contains_key(&connection) { break; } broker.denied(); }
                    _ => break,
                }
            }
        }
    }
    fence.revoke();
    cancel.cancel();
    for connection in connections
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .values()
    {
        connection.cancel.cancel();
    }
    let _ = tokio::time::timeout(
        Duration::from_millis(250),
        channel.send(&Parent::Shutdown, None),
    )
    .await;
    while tasks.join_next().await.is_some() {}
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while matches!(process.try_wait(), Ok(None)) && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let _ = process.kill();
    let _ = process.wait();
    process.report_exit(is_requested).await;
    connections
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clear();
}
