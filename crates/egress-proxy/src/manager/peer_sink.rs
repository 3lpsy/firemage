use crate::sink::{EgressSink, ProxyEvent, WebSocketSink};
use std::{net::IpAddr, sync::Arc};

pub(super) struct PeerSink {
    pub inner: Arc<dyn EgressSink>,
    pub guest: IpAddr,
}
impl EgressSink for PeerSink {
    fn emit(&self, mut event: ProxyEvent) {
        event.guest = Some(self.guest);
        self.inner.emit(event);
    }
    fn websocket(&self, mut event: ProxyEvent) -> Arc<dyn WebSocketSink> {
        event.guest = Some(self.guest);
        Arc::new(PeerWebSocket {
            inner: self.inner.websocket(event),
            guest: self.guest,
        })
    }
}
struct PeerWebSocket {
    inner: Arc<dyn WebSocketSink>,
    guest: IpAddr,
}
impl WebSocketSink for PeerWebSocket {
    fn update(&self, mut event: ProxyEvent) {
        event.guest = Some(self.guest);
        self.inner.update(event);
    }
}
