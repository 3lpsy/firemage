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
pub(crate) fn convert(event: ProxyEvent, guest: std::net::Ipv4Addr) -> NetworkEvent {
    let (kind, detail) = match &event.kind {
        ProxyKind::Http | ProxyKind::Connect => (NetworkEventKind::Http, event.detail.clone()),
        ProxyKind::Tunnel { name, target } => (
            NetworkEventKind::Tunnel,
            Some(json!({"name": name, "target": format!("{}:{}", target.0, target.1)})),
        ),
    };
    NetworkEvent {
        id: 0,
        at: event.at_ms,
        run: None,
        kind,
        proto: Some("tcp".into()),
        src: Some(guest.into()),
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
