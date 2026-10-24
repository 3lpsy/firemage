use super::capture::Captures;
use firemage_egress_proxy::{EgressSink, ProxyEvent, ProxyKind};
use firemage_wire::{NetworkEvent, NetworkEventKind};
use serde_json::json;

/// Routes proxy and tunnel outcomes to the VM's capture; VMs without one drop the event,
/// which is how "egress on, monitoring off" needs no per-VM plumbing.
pub(crate) struct RuntimeSink {
    pub captures: Captures,
}
impl EgressSink for RuntimeSink {
    fn websocket(
        &self,
        event: ProxyEvent,
    ) -> std::sync::Arc<dyn firemage_egress_proxy::WebSocketSink> {
        let capture = self
            .captures
            .lock()
            .expect("captures")
            .get(&event.vm)
            .cloned();
        capture
            .and_then(|capture| super::websocket::bind(capture, event))
            .unwrap_or_else(|| std::sync::Arc::new(NoopWebSocket))
    }

    fn emit(&self, event: ProxyEvent) {
        let capture = self
            .captures
            .lock()
            .expect("captures")
            .get(&event.vm)
            .cloned();
        if let Some(capture) = capture {
            capture.offer(convert(event, capture.guest));
        }
    }
}

/// Maps a proxy outcome onto the stored event shape; the guest is the source of every row.
pub(crate) fn convert(event: ProxyEvent, guest: std::net::IpAddr) -> NetworkEvent {
    let proto = match &event.kind {
        ProxyKind::Socks {
            transport: firemage_wire::SocksTransport::Udp,
        } => "udp",
        _ => "tcp",
    };
    let (kind, detail) = match &event.kind {
        ProxyKind::Socks { transport } => (
            NetworkEventKind::Tunnel,
            Some(json!({"protocol":"socks5","transport":transport,"route":event.detail})),
        ),
        ProxyKind::Http | ProxyKind::Connect => (NetworkEventKind::Http, event.detail.clone()),
        ProxyKind::UnixTunnel { name, grant } => (
            NetworkEventKind::Tunnel,
            Some(json!({"name": name, "target": format!("unix:{grant}")})),
        ),
        ProxyKind::Tunnel { name, target } => (
            NetworkEventKind::Tunnel,
            Some(
                json!({"name": name, "target": if target.0.contains(':') { format!("[{}]:{}", target.0, target.1) } else { format!("{}:{}", target.0, target.1) }}),
            ),
        ),
    };
    NetworkEvent {
        id: 0,
        at: event.at_ms,
        run: None,
        kind,
        proto: Some(proto.into()),
        src: Some(event.guest.unwrap_or(guest)),
        src_port: None,
        dst: None,
        dst_port: event.port,
        host: event.host,
        method: event.method,
        path: event.path,
        status: event.status,
        rule: event.rule,
        verdict: event.verdict,
        reason: event.reason,
        bytes_in: event.bytes_in,
        bytes_out: event.bytes_out,
        duration_ms: Some(event.duration_ms),
        headers: event.headers,
        detail,
    }
}

struct NoopWebSocket;
impl firemage_egress_proxy::WebSocketSink for NoopWebSocket {
    fn update(&self, _: ProxyEvent) {}
}
