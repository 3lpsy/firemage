use super::{Registration, Shared, short_reason};
use crate::{
    counting::Counted,
    http,
    resolve::{self, Scope},
    sink::{ProxyEvent, ProxyKind},
};
use firemage_egress_policy::{TcpTunnel, TunnelDestination};
use firemage_wire::Verdict;
use std::sync::Arc;
use tokio::{net::TcpStream, sync::OwnedSemaphorePermit};

/// Serves one guest connection on `port`: the HTTP proxy or the tunnel listening there.
pub(super) async fn connection(
    stream: TcpStream,
    port: u16,
    vm: String,
    mut entry: Registration,
    shared: Arc<Shared>,
    permit: OwnedSemaphorePermit,
) {
    if entry.brokers.iter().any(|route| route.port == port) {
        serve(stream, port, vm, entry, shared, permit).await;
        return;
    }
    let operation = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        firemage_outbound::OperationSecrets::new(entry.secrets.clone()),
    )
    .await;
    let Ok(Ok(operation)) = operation else {
        return;
    };
    entry.secrets = Arc::new(operation.clone());
    entry.cancel = entry.cancel.child_token();
    let cancel = entry.cancel.clone();
    // Upgrades outlive the HTTP driver; keep revocation active until their children drain.
    entry.tasks = tokio_util::task::TaskTracker::new();
    let tasks = entry.tasks.clone();
    let work = async move {
        serve(stream, port, vm, entry, shared, permit).await;
        tasks.close();
        tasks.wait().await;
    };
    tokio::pin!(work);
    tokio::select! {_= &mut work=>return,_=operation.revoked()=>cancel.cancel()}
    work.await;
}

async fn serve(
    stream: TcpStream,
    port: u16,
    vm: String,
    entry: Registration,
    shared: Arc<Shared>,
    permit: OwnedSemaphorePermit,
) {
    let guest = match stream.peer_addr() {
        Ok(peer) => peer.ip(),
        Err(_) => return,
    };
    let sink: Arc<dyn crate::sink::EgressSink> = Arc::new(super::peer_sink::PeerSink {
        inner: shared.sink.clone(),
        guest,
    });
    if let Some(route) = entry.brokers.iter().find(|route| route.port == port) {
        if route.cancel.is_cancelled() {
            return;
        }
        let cancel = route.cancel.child_token();
        let work = route.handler.serve(super::BrokerConnection {
            stream,
            vm,
            run: route.run.clone(),
            generation: route.generation,
            guest,
            cancel: cancel.clone(),
        });
        tokio::pin!(work);
        tokio::select! {
            _ = &mut work => return,
            _ = route.cancel.cancelled() => cancel.cancel(),
        }
        work.await;
        return;
    }
    if entry
        .policy
        .socks_listener
        .as_ref()
        .is_some_and(|listener| listener.port == port)
    {
        crate::socks::serve(
            stream,
            &vm,
            &entry.policy,
            entry.secrets.clone(),
            &entry.cancel,
            sink,
            &entry.socks_budget,
            shared.socks_udp.clone(),
        )
        .await;
    } else if let Some(policy) = entry.policy.http.clone().filter(|p| p.port == port) {
        http::serve(
            stream,
            Arc::new(http::Context {
                client_identities: shared.client_identities.get().cloned(),
                policy: Arc::new(policy),
                _permit: permit,
                ca: shared.ca.clone(),
                cancel: entry.cancel,
                tasks: entry.tasks,
                secrets: entry.secrets,
                vm,
                sink: sink.clone(),
                body_budget: shared.body_budget.clone(),
            }),
        )
        .await;
    } else if let Some(tunnel) = entry.policy.tunnels.iter().find(|t| t.listen_port == port) {
        let event = tunnel_session(stream, tunnel, &entry, &vm).await;
        sink.emit(event);
    }
}

async fn tunnel_session(
    stream: TcpStream,
    tunnel: &TcpTunnel,
    entry: &Registration,
    vm: &str,
) -> ProxyEvent {
    let started = std::time::Instant::now();
    let (kind, host, port) = match &tunnel.destination {
        TunnelDestination::Tcp { host, port } => (
            ProxyKind::Tunnel {
                name: tunnel.name.clone(),
                target: (host.clone(), *port),
            },
            host.clone(),
            Some(*port),
        ),
        TunnelDestination::Unix { grant } => (
            ProxyKind::UnixTunnel {
                name: tunnel.name.clone(),
                grant: grant.clone(),
            },
            format!("unix:{grant}"),
            None,
        ),
    };
    let (mut stream, guest) = Counted::new(stream);
    // One client span per tunnel, from dial to close; a Unix grant reaches no network peer.
    let unit = firemage_trace_context::Unit::new(firemage_trace_context::Operation::EgressRequest)
        .with_vm(vm);
    // A setup error can name the granted Unix path or the upstream proxy.
    let result = unit.run_reported(async {
        if let TunnelDestination::Tcp { host, port } = &tunnel.destination {
            firemage_trace_context::note_peer(&format!("{host}:{port}"), None);
        }
        // Unix setup owns its child until reaped. Never drop setup on registration cancellation.
        let upstream: firemage_outbound::transport::Stream = match &tunnel.destination {
            TunnelDestination::Unix { grant } => {
                let resolved = entry.unix_grants.iter().find(|g| g.name() == grant)
                    .ok_or_else(|| anyhow::anyhow!("Unix socket grant unavailable"))?;
                Box::new(firemage_unix_tunnel::connect(resolved, &entry.cancel).await?)
            }
            TunnelDestination::Tcp { host, port } => {
                let work = async {
                    let upstream = tunnel.upstream.as_ref()
                        .ok_or_else(|| anyhow::anyhow!("unresolved tunnel upstream"))?.resolved_proxy()?;
                    let target = resolve::target(host, *port, &tunnel.allowed_ips,
                        Scope::Routable, upstream).await?;
                    tokio::time::timeout(std::time::Duration::from_secs(10),
                        crate::transport::connect(&target, upstream, entry.secrets.as_ref())).await?
                };
                tokio::select! { _ = entry.cancel.cancelled() => return Ok(()), result = work => result? }
            }
        };
        let (mut upstream, _) = Counted::new(upstream);
        tokio::select! {
            _ = entry.cancel.cancelled() => Ok(()),
            result = tokio::io::copy_bidirectional(&mut stream, &mut upstream) => result.map(|_| ()).map_err(Into::into),
        }
    }, |_| "upstream tunnel failed").await;
    let mut event = ProxyEvent::new(vm, kind, Verdict::Allowed);
    event.host = Some(host);
    event.port = port;
    event.rule = Some(tunnel.name.clone());
    let upstream = tunnel
        .upstream
        .as_ref()
        .and_then(|route| route.resolved_proxy().ok())
        .flatten();
    event.detail = Some(
        serde_json::json!({"upstream": {"mode": if upstream.is_some() {"proxy"} else {"direct"}, "url": upstream.map(|proxy| &proxy.url)}}),
    );
    event.bytes_out = guest.read.load(std::sync::atomic::Ordering::Relaxed);
    event.bytes_in = guest.written.load(std::sync::atomic::Ordering::Relaxed);
    event.duration_ms = started.elapsed().as_millis() as u64;
    if let Err(error) = result {
        event.verdict = Verdict::Failed;
        event.reason = Some(short_reason(&error));
    }
    event
}
