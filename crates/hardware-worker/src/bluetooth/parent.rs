use crate::{
    channel::Channel,
    handle::{Connections, WorkerHandle},
    message::{Parent, Worker},
};
use anyhow::{Result, ensure};
use firemage_hardware_bluetooth::{BluetoothBroker, BluetoothRequest};
use firemage_hardware_broker::bluetooth::BluetoothAuthority;
use std::{
    os::{fd::AsRawFd, unix::net::UnixDatagram},
    sync::{Arc, Mutex, atomic::AtomicU64},
    time::Duration,
};

/// `label` names the worker in relayed log lines; it must be unique among running workers.
pub async fn spawn_bluetooth(
    uid: u32,
    gid: u32,
    generation: u64,
    label: &str,
    authority: Arc<BluetoothAuthority>,
) -> Result<WorkerHandle> {
    ensure!(generation > 0, "invalid hardware generation");
    let config = firemage_hardware_bluetooth::private_bus_config(uid)?;
    let (parent, child) = UnixDatagram::pair()?;
    let process = firemage_worker_sandbox::launch_private_bus(
        &firemage_worker_sandbox::LaunchConfig {
            uid,
            gid,
            program: firemage_worker_sandbox::WorkerProgram::Hardware,
            cgroup_fd: None,
            label: firemage_logging::WorkerLabel {
                kind: "bluetooth",
                id: label.to_owned(),
            },
        },
        &child,
        &config,
    )?;
    drop(child);
    let channel = Arc::new(Channel::new(parent)?);
    let fence = authority.fence();
    let cancel = fence.cancellation();
    let connections = Connections::default();
    let events = authority.events()?;
    channel
        .send(
            &Parent::Initialize {
                generation,
                bluetooth_uid: Some(uid),
            },
            None,
        )
        .await?;
    let (ready, receive) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(supervise(
        channel.clone(),
        authority,
        cancel.clone(),
        connections.clone(),
        process,
        events,
        ready,
    ));
    if !matches!(
        tokio::time::timeout(Duration::from_secs(20), receive).await,
        Ok(Ok(()))
    ) {
        fence.revoke();
        let _ = task.await;
        anyhow::bail!("private Bluetooth worker unavailable");
    }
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
    authority: Arc<BluetoothAuthority>,
    cancel: tokio_util::sync::CancellationToken,
    connections: Connections,
    mut process: firemage_worker_sandbox::WorkerProcess,
    mut events: tokio::sync::mpsc::Receiver<firemage_hardware_bluetooth::BluetoothEvent>,
    ready: tokio::sync::oneshot::Sender<()>,
) {
    let mut ready = Some(ready);
    let mut tasks = tokio::task::JoinSet::new();
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    let mut is_requested = false;
    let mut highest = 0u64;
    let mut seen = std::collections::BTreeSet::new();
    loop {
        tokio::select! {biased;
            _=cancel.cancelled()=>{is_requested=true;break},
            _=tick.tick()=>{
                if !matches!(process.try_wait(),Ok(None)){break;}
                let Ok(active) = connections.lock().map(|connections| !connections.is_empty()) else { break; };
                if active {let _=authority.renew().await;}
            },
            Some(_)=tasks.join_next(),if !tasks.is_empty()=>{},
            event=events.recv()=>{
                let Some(event)=event else{break;};
                let result=async{let (payload,length)=crate::payload::seal_bytes(&serde_json::to_vec(&event)?)?;tokio::time::timeout(Duration::from_secs(5),channel.send(&Parent::BluetoothEvent{length},Some(payload.as_raw_fd()))).await??;anyhow::Ok(())}.await;
                if result.is_err(){break;}
            },
            message=channel.receive::<Worker>()=>{
                let Ok((message,fd))=message else{break;};
                let Ok(mut live) = connections.lock() else { break; };
                match (message,fd){
                    (Worker::Ready,None)=>{if let Some(ready)=ready.take(){let _=ready.send(());}else{break;}},
                    (Worker::BluetoothRequest{request,length},Some(fd))=>{
                        if request==0||request<=highest.saturating_sub(16384)||!seen.insert(request)||tasks.len()>=64{break;}
                        highest=highest.max(request);seen.retain(|id|*id>highest.saturating_sub(16384));
                        let operation=crate::payload::read_bytes(fd,length).and_then(|bytes|Ok(serde_json::from_slice::<BluetoothRequest>(&bytes)?));
                        let Ok(operation)=operation else{break;};
                        if live.is_empty()&&!matches!(operation,BluetoothRequest::Objects){break;}
                        let channel=channel.clone();let authority=authority.clone();
                        tasks.spawn(async move{
                            let reply=tokio::time::timeout(Duration::from_secs(10),authority.request(operation)).await;
                            let result=async{
                                if let Ok(Ok(reply))=reply{let (payload,length)=crate::payload::seal_bytes(&serde_json::to_vec(&reply)?)?;channel.send(&Parent::BluetoothReply{request,length},Some(payload.as_raw_fd())).await?;}
                                else{let reason=match reply {Ok(Err(error))=>firemage_hardware_bluetooth::BluetoothFailure::from_error(&error),_=>firemage_hardware_bluetooth::BluetoothFailure::Unavailable};channel.send(&Parent::BluetoothDenied{request,reason},None).await?;}
                                anyhow::Ok(())
                            };
                            let _=tokio::time::timeout(Duration::from_secs(5),result).await;
                        });
                    }
                    (Worker::Denied{connection:0},None)=>{if !live.is_empty(){authority.denied();}},
                    (Worker::Closed{connection,bytes_up,bytes_down},None)=>{if let Some(connection)=live.remove(&connection){connection.cancel.cancel();let _=connection.finished.send((bytes_up,bytes_down));}},
                    _=>break,
                }
            }
        }
    }
    authority.revoke();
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
    authority.shutdown().await;
    let _ = process.kill();
    let _ = process.wait();
    process.report_exit(is_requested).await;
    connections
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clear();
}
