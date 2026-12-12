#![allow(unsafe_code)]
use crate::{
    WorkerConfig,
    control::{Channel, ParentMessage, WorkerMessage},
};
use firemage_svcmap_proxy::{
    BoxStream, Connector, EventSink, PreparedTls, ProxyConfig, ServiceObservation,
};
use std::{
    collections::HashMap,
    io,
    os::{
        fd::{FromRawFd, OwnedFd},
        unix::net::UnixDatagram,
    },
    sync::{Arc, Mutex},
};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;
struct Context {
    generation: u64,
    pending: Mutex<HashMap<u64, oneshot::Sender<io::Result<OwnedFd>>>>,
    outgoing: mpsc::Sender<WorkerMessage>,
    cancel: CancellationToken,
    events: Mutex<HashMap<u64, ServiceObservation>>,
    event_limit: usize,
}
#[async_trait::async_trait]
impl Connector for Context {
    async fn connect(&self, route_id: &str, connection_id: u64) -> io::Result<BoxStream> {
        let (send, receive) = oneshot::channel();
        self.pending
            .lock()
            .map_err(|_| {
                self.cancel.cancel();
                io::Error::other("service connection queue unavailable")
            })?
            .insert(connection_id, send);
        tokio::select! {
            _ = self.cancel.cancelled() => return Err(io::Error::other("service cancelled")),
            sent = self.outgoing.send(WorkerMessage::Connect {
                request_id: connection_id,
                route_id: route_id.into(),
                generation: self.generation,
            }) => sent.map_err(|_| io::Error::other("service broker closed"))?,
        }
        let fd = receive
            .await
            .map_err(|_| io::Error::other("service broker closed"))
            .and_then(|result| result)
            .inspect_err(|error| {
                tracing::debug!(route = route_id, id = connection_id, generation = self.generation,
                    stage = "descriptor_receive", kind = ?error.kind(), errno = error.raw_os_error(),
                    error = %format_args!("{error:#}"), "service connection rejected");
            })?;
        let stream = std::net::TcpStream::from(fd);
        stream.set_nonblocking(true).inspect_err(|error| {
            tracing::debug!(route = route_id, id = connection_id, generation = self.generation,
                stage = "descriptor_nonblocking", kind = ?error.kind(), errno = error.raw_os_error(),
                error = %format_args!("{error:#}"), "service descriptor registration failed");
        })?;
        let stream = tokio::net::TcpStream::from_std(stream).inspect_err(|error| {
            tracing::debug!(route = route_id, id = connection_id, generation = self.generation,
                stage = "descriptor_registration", kind = ?error.kind(), errno = error.raw_os_error(),
                error = %format_args!("{error:#}"), "service descriptor registration failed");
        })?;
        tracing::debug!(
            route = route_id,
            id = connection_id,
            generation = self.generation,
            stage = "descriptor_registered",
            "service connection stage completed"
        );
        Ok(Box::new(stream))
    }
    fn release(&self, connection_id: u64) {
        if let Ok(mut pending) = self.pending.lock() {
            pending.remove(&connection_id);
        } else {
            self.cancel.cancel();
        }
        if self
            .outgoing
            .try_send(WorkerMessage::Release { connection_id })
            .is_err()
        {
            self.cancel.cancel();
        }
    }
}
impl EventSink for Context {
    fn observe(&self, event: ServiceObservation) {
        let Ok(mut events) = self.events.lock() else {
            return;
        };
        if event.state == firemage_svcmap_proxy::ServiceConnectionState::Closed {
            events.remove(&event.connection_id);
            if self
                .outgoing
                .try_send(WorkerMessage::Observe(event))
                .is_err()
            {
                self.cancel.cancel();
            }
        } else if events.contains_key(&event.connection_id) || events.len() < self.event_limit {
            events.insert(event.connection_id, event);
        }
    }
}
/// Called before application initialization, using only inherited descriptors 3 and 4.
pub fn run_inherited() -> io::Result<()> {
    unsafe {
        libc::close(5);
    }
    let channel = unsafe { UnixDatagram::from_raw_fd(3) };
    channel.set_read_timeout(Some(std::time::Duration::from_secs(10)))?;
    let (message, fd) = crate::control::receive::<ParentMessage>(&channel)?;
    let ParentMessage::Initialize(config) = message else {
        return Err(io::Error::other("missing service initialization"));
    };
    if fd.is_some() {
        return Err(io::Error::other("unexpected service setup descriptor"));
    }
    config.definition.ensure_valid().map_err(io::Error::other)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async move {
        let channel = Arc::new(Channel::new(channel)?);
        let listener = if config.definition.listener.is_udp() {
            None
        } else {
            let listener = unsafe { std::net::TcpListener::from_raw_fd(4) };
            listener.set_nonblocking(true)?;
            Some(tokio::net::TcpListener::from_std(listener)?)
        };
        crate::security::confine(
            config.definition.limits.max_connections,
            config.resources.memory_mib,
        )?;
        let tls = Arc::new(
            PreparedTls::new(&config.definition, &config.material)
                .map_err(|_| io::Error::other("service TLS configuration rejected"))?,
        );
        channel
            .send(
                &WorkerMessage::Ready {
                    certificate_expiry: tls.certificate_expiry(),
                },
                None,
            )
            .await?;
        run(channel, *config, listener, tls).await
    })
}
async fn run(
    channel: Arc<Channel>,
    config: WorkerConfig,
    listener: Option<tokio::net::TcpListener>,
    tls: Arc<PreparedTls>,
) -> io::Result<()> {
    let (send, mut receive) =
        mpsc::channel(config.definition.limits.max_connections as usize * 4 + 32);
    let cancel = CancellationToken::new();
    let context = Arc::new(Context {
        generation: config.generation,
        pending: Mutex::new(HashMap::new()),
        outgoing: send,
        cancel: cancel.clone(),
        events: Mutex::new(HashMap::new()),
        event_limit: config.definition.limits.max_connections as usize,
    });
    let proxy = Arc::new(ProxyConfig {
        record_client_addresses: config.record_client_addresses,
        bandwidth: Arc::new(firemage_svcmap_proxy::Bandwidth::new(
            config.definition.limits.max_bytes_per_second,
        )),
        definition: config.definition.clone(),
        tls,
        connector: context.clone(),
        sink: context.clone(),
        cancel: cancel.clone(),
    });
    let service = tokio::spawn(async move {
        if let Some(listener) = listener {
            firemage_svcmap_proxy::serve(listener, proxy).await
        } else {
            std::future::pending().await
        }
    });
    let mut tick = tokio::time::interval(std::time::Duration::from_millis(250));
    let result = loop {
        tokio::select! {
            _ = cancel.cancelled() => break Err(io::Error::other("service control queue exceeded capacity")),

            Some(message)=receive.recv()=>{if let Err(e)=send_control(&channel, &message, &cancel).await{break Err(e);}},
            _=tick.tick()=>{
                let events: Vec<_> = match context.events.lock() { Ok(mut events) => events.drain().map(|(_, event)| event).collect(), Err(_) => continue };
                for event in events {if send_control(&channel, &WorkerMessage::Observe(event), &cancel).await.is_err(){cancel.cancel();break;}}
            },
            message=channel.receive::<ParentMessage>()=>{
                let (message,fd)=match message{Ok(v)=>v,Err(e)=>break Err(e)};
                match message {
                    ParentMessage::Connected{request_id}=>{
                        let Some(fd)=fd else{break Err(io::Error::other("missing guest descriptor"));};
                        let Ok(mut pending) = context.pending.lock() else { break Err(io::Error::other("service connection queue unavailable")) }; if let Some(reply)=pending.remove(&request_id){let _=reply.send(Ok(fd));}
                    }
                    _ if fd.is_some()=>break Err(io::Error::other("unexpected service descriptor")),
                    ParentMessage::Rejected{request_id}=>{let Ok(mut pending) = context.pending.lock() else { break Err(io::Error::other("service connection queue unavailable")) }; if let Some(reply)=pending.remove(&request_id){let _=reply.send(Err(io::Error::other("service target unavailable")));}},
                    ParentMessage::Datagram{packet_id,association,direction,bytes}=>{
                        if !config.definition.listener.is_udp()||bytes.len()>config.definition.limits.max_udp_datagram_bytes as usize{break Err(io::Error::other("invalid service datagram"));}
                        if let Err(e)=send_control(&channel, &WorkerMessage::Datagram{packet_id,association,direction,bytes}, &cancel).await{break Err(e);}
                    }
                    ParentMessage::Shutdown=>break Ok(()),
                    _=>break Err(io::Error::other("unexpected service control request")),
                }
            }
        }
    };
    cancel.cancel();
    service.abort();
    let _ = service.await;
    result
}

async fn send_control(
    channel: &Channel,
    message: &WorkerMessage,
    cancel: &CancellationToken,
) -> io::Result<()> {
    tokio::select! {
        _ = cancel.cancelled() => Err(io::Error::other("service cancelled")),
        sent = channel.send(message, None) => sent,
    }
}

#[cfg(test)]
mod tests;
