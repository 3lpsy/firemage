use super::{
    broker::now_ms,
    state::{Context, Session},
};
use firemage_svcmap_worker::{
    DatagramDirection, ServiceConnectionState, ServiceObservation, ServiceProtocol,
    ServiceTermination, WorkerHandle,
};
use std::{
    collections::HashMap,
    net::SocketAddr,
    os::fd::{AsFd, OwnedFd},
    sync::Arc,
};
use tokio::{net::UdpSocket, sync::mpsc};

pub fn spawn(session: Arc<Session>, worker: Arc<WorkerHandle>, socket: UdpSocket) {
    let tracker = session.tasks.clone();
    tracker.spawn(async move {
        let socket = Arc::new(socket);
        let mut peers = HashMap::<SocketAddr, mpsc::Sender<Vec<u8>>>::new();
        let limit = session.definition.limits.max_udp_datagram_bytes as usize;
        let mut buffer = vec![0; limit + 1];
        let mut sequence = 1u64;
        loop {
            let received = tokio::select! {
                _ = session.cancel.cancelled() => break,
                received = socket.recv_from(&mut buffer) => received,
            };
            let Ok((length, peer)) = received else { break };
            if length > limit || peer.ip().is_unspecified() || peer.ip().is_multicast() {
                continue;
            }
            peers.retain(|_, sender| !sender.is_closed());
            if !peers.contains_key(&peer) {
                let per_client = peers
                    .keys()
                    .filter(|address| address.ip() == peer.ip())
                    .count();
                if peers.len() >= session.definition.limits.max_udp_associations as usize
                    || per_client >= session.definition.limits.max_connections_per_client as usize
                {
                    continue;
                }
                let (sender, receiver) = mpsc::channel(4);
                let association = sequence;
                sequence = sequence.wrapping_add(1).max(1);
                let session = session.clone();
                let worker = worker.clone();
                let socket = socket.clone();
                session.tasks.clone().spawn(async move {
                    let _ = association_loop(session, worker, socket, peer, association, receiver)
                        .await;
                });
                peers.insert(peer, sender);
            }
            if let Some(sender) = peers.get(&peer) {
                let _ = sender.try_send(buffer[..length].to_vec());
            }
        }
    });
}

async fn association_loop(
    session: Arc<Session>,
    worker: Arc<WorkerHandle>,
    listener: Arc<UdpSocket>,
    peer: SocketAddr,
    association: u64,
    mut input: mpsc::Receiver<Vec<u8>>,
) -> anyhow::Result<()> {
    let host_permit = session.host_permits.clone().try_acquire_owned()?;
    let udp_host_permit = session.udp_host_permits.clone().try_acquire_owned()?;
    let map_permit = session.permits.clone().try_acquire_owned()?;
    let route = &session
        .definition
        .routes
        .first()
        .ok_or_else(|| anyhow::anyhow!("UDP service route missing"))?
        .id;
    let target = session.target(route, session.generation).await?;
    let _activity = target.tasks.token();
    anyhow::ensure!(!target.cancel.is_cancelled(), "service target was revoked");
    let socket = super::sockets::bind_udp(SocketAddr::new(target.gateway, 0))?;
    let socket_mark = super::sockets::mark_udp_service(&socket, target.address.is_ipv6())?;
    socket
        .connect(SocketAddr::new(target.address, target.port))
        .await?;
    let id = uuid::Uuid::new_v4().to_string();
    let retained: OwnedFd = socket.as_fd().try_clone_to_owned()?;
    let pending = super::pending::PendingGrant::new(target.vm_id.clone(), id.clone(), retained)
        .with_quarantine(std::time::Duration::from_secs(120))
        .with_permits(vec![host_permit, udp_host_permit, map_permit]);
    firemage_network::grant_service_connection(
        &target.vm_id,
        &id,
        firemage_network::ServiceConnectionGrant {
            family: firemage_wire::AddressFamily::of(target.address),
            transport: firemage_network::ServiceTransport::Udp,
            socket_mark,
            gateway_port: socket.local_addr()?.port(),
            guest_port: target.port,
        },
    )
    .await?;
    let context = Context {
        id: id.clone(),
        route_id: route.clone(),
        target: target.clone(),
        started_at_ms: now_ms(),
    };
    session
        .lock_state(&session.udp_contexts)?
        .insert(association, context);
    let result = relay(
        &session,
        &worker,
        &listener,
        (association, peer),
        &socket,
        &target,
        &mut input,
    )
    .await;
    if result.is_err() {
        session.finish_observation(association, "io-error");
    }
    session
        .lock_state(&session.udp_contexts)?
        .remove(&association);
    drop(pending);
    // Preserve the bound source port briefly so late replies cannot enter a new run immediately.
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(120)).await;
        drop(socket);
    });
    result
}

async fn relay(
    session: &Session,
    worker: &WorkerHandle,
    listener: &UdpSocket,
    identity: (u64, SocketAddr),
    socket: &UdpSocket,
    target: &super::state::Target,
    input: &mut mpsc::Receiver<Vec<u8>>,
) -> anyhow::Result<()> {
    let (association, peer) = identity;
    let limits = &session.definition.limits;
    let mut buffer = vec![0; limits.max_udp_datagram_bytes as usize + 1];
    let mut bytes_in = 0u64;
    let mut bytes_out = 0u64;
    let started = tokio::time::Instant::now();
    let mut last = started;
    let mut termination = ServiceTermination::PeerEof;
    loop {
        tokio::select! {
            _ = target.cancel.cancelled() => {termination = ServiceTermination::Cancelled; break;}
            _ = session.cancel.cancelled() => {termination = ServiceTermination::Cancelled; break;}
            _ = tokio::time::sleep_until(last + std::time::Duration::from_secs(u64::from(limits.udp_idle_timeout_secs))) => {termination = ServiceTermination::IdleTimeout; break;}
            message = input.recv() => {
                let Some(bytes) = message else {break};
                if session.target(&session.definition.routes.first().ok_or_else(|| anyhow::anyhow!("UDP service route missing"))?.id, session.generation).await.is_err() || target.cancel.is_cancelled() {termination = ServiceTermination::Cancelled; break;}
                if !session.lock_state(&session.udp_budget)?.is_within_rate(bytes.len(), limits.max_bytes_per_second) {continue;}
                let output = tokio::time::timeout(std::time::Duration::from_secs(1), worker.datagram(association, DatagramDirection::ToGuest, bytes.clone())).await??;
                anyhow::ensure!(output == bytes, "service worker altered opaque UDP payload");
                if session.target(&session.definition.routes.first().ok_or_else(|| anyhow::anyhow!("UDP service route missing"))?.id, session.generation).await.is_err() || target.cancel.is_cancelled() {termination = ServiceTermination::Cancelled; break;}
                super::udp_send::send(session, target, socket, &output, None).await?; bytes_in = bytes_in.saturating_add(output.len() as u64); last = tokio::time::Instant::now();
            }
            response = socket.recv(&mut buffer) => {
                let length = response?;
                if length > limits.max_udp_datagram_bytes as usize || bytes_out.saturating_add(length as u64) > bytes_in.saturating_mul(u64::from(limits.udp_amplification_ratio)) {continue;}
                if !session.lock_state(&session.udp_budget)?.is_within_rate(length, limits.max_bytes_per_second) {continue;}
                let bytes = buffer[..length].to_vec();
                let output = tokio::time::timeout(std::time::Duration::from_secs(1), worker.datagram(association, DatagramDirection::ToClient, bytes.clone())).await??;
                anyhow::ensure!(output == bytes, "service worker altered opaque UDP payload");
                if session.target(&session.definition.routes.first().ok_or_else(|| anyhow::anyhow!("UDP service route missing"))?.id, session.generation).await.is_err() || target.cancel.is_cancelled() {termination = ServiceTermination::Cancelled; break;}
                super::udp_send::send(session, target, listener, &output, Some(peer)).await?; bytes_out = bytes_out.saturating_add(output.len() as u64); last = tokio::time::Instant::now();
            }
        }
        observe(
            session,
            (association, peer),
            bytes_in,
            bytes_out,
            started,
            ServiceConnectionState::Open,
            None,
        );
    }
    observe(
        session,
        (association, peer),
        bytes_in,
        bytes_out,
        started,
        ServiceConnectionState::Closed,
        Some(termination),
    );
    Ok(())
}
fn observe(
    session: &Session,
    identity: (u64, SocketAddr),
    bytes_in: u64,
    bytes_out: u64,
    started: tokio::time::Instant,
    state: ServiceConnectionState,
    termination: Option<ServiceTermination>,
) {
    let (association, peer) = identity;
    session.record(ServiceObservation {
        connection_id: association,
        route_id: session.definition.routes[0].id.clone(),
        protocol: ServiceProtocol::Udp,
        state,
        bytes_in,
        bytes_out,
        duration_ms: started.elapsed().as_millis().min(u64::MAX as u128) as u64,
        termination,
        http: None,
        hostname: None,
        client_address: session.record_client_addresses.then_some(peer),
    });
}
