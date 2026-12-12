use firemage_wire_network::NetworkEvent;
use tokio::sync::mpsc::Sender;

/// Receives events on the reader threads, so it must never block; `false` means dropped.
pub trait Sink: Send + Sync {
    fn emit(&self, event: NetworkEvent) -> bool;
}

/// Channel-backed sink: a full or closed channel drops the event.
pub struct Bounded(Sender<NetworkEvent>);

impl Bounded {
    pub fn new(tx: Sender<NetworkEvent>) -> Self {
        Self(tx)
    }
}

impl Sink for Bounded {
    fn emit(&self, event: NetworkEvent) -> bool {
        self.0.try_send(event).is_ok()
    }
}
