use crate::datagrams::PendingPackets;
use crate::{
    control::{Channel, ParentMessage, WorkerMessage},
    *,
};
use std::{
    collections::{BTreeSet, HashMap},
    io,
    os::{fd::AsRawFd, unix::net::UnixDatagram},
    sync::{Arc, Mutex, atomic::AtomicU64},
    time::Duration,
};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;
pub async fn spawn(
    config: WorkerConfig,
    listener: Option<std::net::TcpListener>,
    broker: Arc<dyn Broker>,
) -> io::Result<WorkerHandle> {
    config.definition.ensure_valid().map_err(io::Error::other)?;
    if config.definition.listener.is_udp() != listener.is_none() {
        return Err(io::Error::other("service listener mode mismatch"));
    }
    crate::initialize::ensure_initialization_size(&config)?;
    let (parent, child) = UnixDatagram::pair()?;
    crate::initialize::socket_buffer(&parent)?;
    crate::initialize::socket_buffer(&child)?;
    let mut process = crate::launch::launch(&config, &child, listener.as_ref())?;
    drop(child);
    let channel = Arc::new(Channel::new(parent)?);
    let ready = tokio::time::timeout(Duration::from_secs(15), async {
        channel
            .send(&ParentMessage::Initialize(Box::new(config.clone())), None)
            .await?;
        let (ready, fd) = channel.receive::<WorkerMessage>().await?;
        match ready {
            WorkerMessage::Ready { certificate_expiry } if fd.is_none() => Ok(certificate_expiry),
            _ => Err(io::Error::other("invalid service worker readiness")),
        }
    })
    .await;
    let expiry = match ready {
        Ok(Ok(v)) => v,
        _ => {
            let _ = process.kill();
            let _ = process.wait();
            process.report_exit(false).await;
            return Err(io::Error::other("service worker initialization failed"));
        }
    };
    let cancel = CancellationToken::new();
    let packets = Arc::new(Mutex::new(PendingPackets::default()));
    let task = tokio::spawn(supervise(
        channel.clone(),
        cancel.clone(),
        packets.clone(),
        process,
        config.clone(),
        broker,
    ));
    Ok(WorkerHandle {
        channel,
        cancel,
        task: Mutex::new(Some(task)),
        expiry,
        packets,
        next: AtomicU64::new(1),
        datagram_limit: config.definition.limits.max_udp_datagram_bytes as usize,
    })
}
async fn supervise(
    channel: Arc<Channel>,
    cancel: CancellationToken,
    packets: Arc<Mutex<PendingPackets>>,
    mut process: crate::launch::WorkerProcess,
    config: WorkerConfig,
    broker: Arc<dyn Broker>,
) {
    let active = Arc::new(Mutex::new(HashMap::<u64, String>::new()));
    let permits = Arc::new(Semaphore::new(
        config.definition.limits.max_pending_connects as usize,
    ));
    let mut tasks = tokio::task::JoinSet::new();
    let mut tick = tokio::time::interval(Duration::from_millis(200));
    let mut highest = 0u64;
    let mut seen = BTreeSet::new();
    let mut budget = crate::budget::ReceiveBudget::new(
        config.definition.limits.max_bytes_per_second,
        config.definition.limits.max_connections,
    );
    let mut is_requested = false;
    loop {
        tokio::select! {
            _=cancel.cancelled()=>{is_requested=true;break},
            _=tick.tick()=>{if !matches!(process.try_wait(),Ok(None)){break;}},
            Some(_)=tasks.join_next(),if !tasks.is_empty()=>{},
            result=channel.receive_budgeted::<WorkerMessage>(&mut budget)=>{
                let Ok((message,None))=result else{break};
                match message {
                    WorkerMessage::Connect{request_id,route_id,generation}=>{
                        if request_id==0||request_id<=highest.saturating_sub(16384)||!seen.insert(request_id)||generation!=config.generation||config.definition.listener.is_udp()||!config.definition.routes.iter().any(|r|r.id==route_id){break;}
                        highest=highest.max(request_id);seen.retain(|id|*id>highest.saturating_sub(16384));
                        let capacity = match active.lock() {
                            Ok(active) => active.len() < config.definition.limits.max_connections as usize,
                            Err(_) => break,
                        };
                        let permit=permits.clone().try_acquire_owned();
                        let Ok(permit)=permit else{if reply(&channel,&cancel,&ParentMessage::Rejected{request_id},None).await.is_err(){break;}continue;};
                        if !capacity{if reply(&channel,&cancel,&ParentMessage::Rejected{request_id},None).await.is_err(){break;}continue;}
                        if let Ok(mut active) = active.lock() { active.insert(request_id,route_id.clone()); } else { break; }
                        let broker=broker.clone();let channel=channel.clone();let active=active.clone();let cancelled=cancel.clone();let timeout=config.definition.limits.connect_timeout_secs;
                        tasks.spawn(async move {
                            let _permit=permit;
                            let connected=tokio::time::timeout(Duration::from_secs(timeout.into()),broker.connect(&route_id,generation,request_id)).await;
                            let delivered=match connected {
                                Ok(Ok(stream)) if !cancelled.is_cancelled()&&active.lock().is_ok_and(|active| active.contains_key(&request_id))=>{
                                    match reply(&channel,&cancelled,&ParentMessage::Connected{request_id},Some(stream.as_raw_fd())).await {
                                        Ok(())=>{tracing::debug!(generation,route=%route_id,id=request_id,stage="descriptor_delivered","service connection stage completed");true},
                                        Err(error)=>{tracing::debug!(generation,route=%route_id,id=request_id,stage="descriptor_delivery",kind=?error.kind(),errno=error.raw_os_error(),error=%format_args!("{error:#}"),"service descriptor delivery failed");false},
                                    }
                                }
                                Ok(Err(error))=>{tracing::debug!(generation,route=%route_id,id=request_id,stage="broker_connect",kind=?error.kind(),errno=error.raw_os_error(),error=%format_args!("{error:#}"),"service connection rejected");false},
                                Err(error)=>{tracing::debug!(generation,route=%route_id,id=request_id,stage="broker_timeout",error=%format_args!("{error:#}"),"service connection rejected");false},
                                _=>{tracing::debug!(generation,route=%route_id,id=request_id,stage="broker_cancelled","service connection rejected");false},
                            };
                            if !delivered {
                                if let Ok(mut active) = active.lock() { active.remove(&request_id); } else { cancelled.cancel(); }
                                broker.release(request_id);
                                let _ = reply(&channel,&cancelled,&ParentMessage::Rejected{request_id},None).await;
                            }
                        });
                    }
                    WorkerMessage::Release{connection_id}=>{let Ok(mut active) = active.lock() else { break }; if active.remove(&connection_id).is_some(){ drop(active); broker.release(connection_id); }},
                    WorkerMessage::Observe(event)=>{
                        let valid = active.lock().is_ok_and(|active| active.get(&event.connection_id).is_some_and(|route| route == &event.route_id));
                        if !valid||!is_valid_observation(&event){break;}broker.observe(event);
                    }
                    WorkerMessage::Datagram{packet_id,association,direction,bytes}=>{
                        let pending = match packets.lock() { Ok(mut packets) => packets.take(packet_id), Err(_) => break };
                        let Ok(pending)=pending else{break;};
                        if let Some((expected,way,reply))=pending {
                            if expected!=association||way!=direction||bytes.len()>config.definition.limits.max_udp_datagram_bytes as usize{break;}
                            let _=reply.send(Ok(bytes));
                        }
                    }
                    _=>break,
                }
            }
        }
    }
    let is_requested = is_requested || cancel.is_cancelled();
    cancel.cancel();
    tasks.abort_all();
    while tasks.join_next().await.is_some() {}
    for id in active
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .drain()
        .map(|(id, _)| id)
    {
        broker.release(id);
    }
    packets
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clear();
    let _ = tokio::time::timeout(
        Duration::from_millis(250),
        channel.send(&ParentMessage::Shutdown, None),
    )
    .await;
    for _ in 0..50 {
        if !matches!(process.try_wait(), Ok(None)) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    if matches!(process.try_wait(), Ok(None)) {
        let _ = process.kill();
        let _ = process.wait();
    }
    process.report_exit(is_requested).await;
}
fn is_valid_observation(event: &ServiceObservation) -> bool {
    event
        .hostname
        .as_ref()
        .is_none_or(|name| firemage_svcmap::normalize_hostname(name).is_ok())
        && event.http.as_ref().is_none_or(|http| {
            http.method.len() <= 32
                && http
                    .method
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
                && http.hostname.len() <= 253
                && firemage_svcmap::normalize_hostname(&http.hostname).is_ok()
                && http.path.len() <= 4096
                && (http.path.starts_with('/') || (http.method == "OPTIONS" && http.path == "*"))
                && !http.path.contains('?')
                && !http.path.chars().any(char::is_control)
                && (100..=599).contains(&http.status)
        })
}

// An unread control socket must not prevent cancellation or child cleanup.
async fn reply(
    channel: &Channel,
    cancel: &CancellationToken,
    message: &ParentMessage,
    fd: Option<std::os::fd::RawFd>,
) -> io::Result<()> {
    tokio::select! {
        biased;
        _ = cancel.cancelled() => Err(io::Error::new(io::ErrorKind::Interrupted, "service worker cancelled")),
        result = tokio::time::timeout(Duration::from_secs(2), channel.send(message, fd)) => {
            result.map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "service control send timed out"))?
        }
    }
}

#[cfg(test)]
mod tests;
