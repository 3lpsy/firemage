use crate::*;
use firemage_svcmap::{ServiceListener, ServiceRoute};
use std::{
    collections::HashMap,
    io,
    net::IpAddr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::AsyncWriteExt,
    net::TcpListener,
    sync::{OwnedSemaphorePermit, Semaphore},
};
use tokio_rustls::TlsAcceptor;

pub(crate) static NEXT_ID: AtomicU64 = AtomicU64::new(1);
pub(crate) struct Admission {
    _permit: OwnedSemaphorePermit,
    client: IpAddr,
    clients: Arc<Mutex<HashMap<IpAddr, u32>>>,
}
impl Drop for Admission {
    fn drop(&mut self) {
        let Ok(mut clients) = self.clients.lock() else {
            return;
        };
        if let Some(n) = clients.get_mut(&self.client) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                clients.remove(&self.client);
            }
        }
    }
}
pub async fn serve(listener: TcpListener, config: Arc<ProxyConfig>) -> io::Result<()> {
    config.definition.ensure_valid().map_err(io::Error::other)?;
    if config.definition.listener.is_udp() {
        return Err(io::Error::other("UDP uses the trusted datagram pump"));
    }
    let permits = Arc::new(Semaphore::new(
        config.definition.limits.max_connections as usize,
    ));
    let clients = Arc::new(Mutex::new(HashMap::new()));
    let mut tasks = tokio::task::JoinSet::new();
    let mut failing = None;
    loop {
        tokio::select! {
            _=config.cancel.cancelled()=>break,
            Some(_)=tasks.join_next(),if !tasks.is_empty()=>{},
            incoming=listener.accept()=>{
                let (socket,peer)=match incoming {
                    Ok(accepted)=>{failing=None;accepted},
                    Err(error)=>{
                        // Logged when the failure kind changes, not on every retry.
                        if failing!=Some(error.kind()){tracing::warn!(error=%error,"service proxy accept failed");failing=Some(error.kind());}
                        let delay=crate::accept::retry_delay(&error).ok_or(error)?;
                        tokio::select!{_=config.cancel.cancelled()=>break,_=tokio::time::sleep(delay)=>{}}
                        continue;
                    }
                };
                let Ok(permit)=permits.clone().try_acquire_owned()else{continue};
                {let Ok(mut counts) = clients.lock() else { break }; let count=counts.entry(peer.ip()).or_insert(0);if *count>=config.definition.limits.max_connections_per_client{continue;}*count+=1;}
                let admission=Arc::new(Admission{_permit:permit,client:peer.ip(),clients:clients.clone()});
                let config=config.clone();tasks.spawn(async move {let bounded=crate::bounded::BoundedStream::wrap(Box::new(socket),config.bandwidth.clone(),config.definition.limits.idle_timeout_secs);let _=connection(bounded,peer,config,admission).await;});
            }
        }
    }
    tasks.abort_all();
    while tasks.join_next().await.is_some() {}
    Ok(())
}
async fn connection(
    mut client: BoxStream,
    peer: std::net::SocketAddr,
    config: Arc<ProxyConfig>,
    admission: Arc<Admission>,
) -> io::Result<()> {
    let deadline = Duration::from_secs(config.definition.limits.handshake_timeout_secs.into());
    let mut sni = None;
    let mut h2 = false;
    if let Some(tls) = &config.tls.frontend {
        let stream = tokio::time::timeout(deadline, TlsAcceptor::from(tls.clone()).accept(client))
            .await
            .map_err(|_| io::Error::other("TLS handshake timeout"))??;
        sni = stream
            .get_ref()
            .1
            .server_name()
            .and_then(|name| firemage_svcmap::normalize_hostname(name).ok());
        h2 = stream.get_ref().1.alpn_protocol() == Some(b"h2".as_slice());
        client = Box::new(stream);
    }
    if matches!(config.definition.listener, ServiceListener::Http { .. }) {
        return crate::http::serve(client, peer, sni, h2, config, admission).await;
    }
    let (route, prefix, protocol) = match &config.definition.listener {
        ServiceListener::Tcp { .. } => (
            config.definition.routes.first(),
            Vec::new(),
            ServiceProtocol::Tcp,
        ),
        ServiceListener::TlsPassthrough { .. } => {
            let (name, prefix) =
                tokio::time::timeout(deadline, crate::hello::server_name(&mut client))
                    .await
                    .map_err(|_| io::Error::other("ClientHello timeout"))??;
            sni = Some(name.clone());
            (
                config.definition.route_for_hostname(&name),
                prefix,
                ServiceProtocol::TlsPassthrough,
            )
        }
        ServiceListener::TlsStream { .. } => (
            sni.as_deref()
                .and_then(|name| config.definition.route_for_hostname(name)),
            Vec::new(),
            ServiceProtocol::TlsStream,
        ),
        _ => return Err(io::Error::other("invalid stream listener")),
    };
    let route = route
        .ok_or_else(|| io::Error::other("unknown service hostname"))?
        .clone();
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let lease = Lease {
        connector: config.connector.clone(),
        id,
    };
    let mut guest = backend(&config, &route, id).await?;
    if !prefix.is_empty() {
        tokio::time::timeout(deadline, guest.write_all(&prefix))
            .await
            .map_err(|_| io::Error::other("passthrough write timeout"))??;
    }
    let mut event = crate::relay::event(id, &route.id, protocol);
    event.bytes_in = prefix.len() as u64;
    event.client_address = config.record_client_addresses.then_some(peer);
    event.hostname = sni.or_else(|| route.hostnames.first().cloned());
    crate::relay::relay(client, guest, config.clone(), event).await;
    drop((lease, admission));
    Ok(())
}
pub(crate) async fn backend(
    config: &ProxyConfig,
    route: &ServiceRoute,
    id: u64,
) -> io::Result<BoxStream> {
    tokio::time::timeout(
        Duration::from_secs(config.definition.limits.connect_timeout_secs.into()),
        async {
            let stream = config.connector.connect(&route.id, id).await?;
            config.tls.backend(route, stream).await
        },
    )
    .await
    .map_err(|_| io::Error::other("service backend timeout"))?
}
