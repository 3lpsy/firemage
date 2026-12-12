use crate::{channel::Channel, handle::Connections, message::Parent};
use firemage_hardware_broker::HardwareFence;
use std::{sync::Arc, time::Duration};

pub(crate) struct ConnectionGuard {
    pub(crate) connections: Connections,
    pub(crate) connection: u64,
    pub(crate) channel: Arc<Channel>,
    pub(crate) fence: HardwareFence,
}
impl Drop for ConnectionGuard {
    fn drop(&mut self) {
        let Ok(connections) = self.connections.lock() else {
            self.fence.revoke();
            return;
        };
        let Some(connection) = connections.get(&self.connection) else {
            return;
        };
        connection.cancel.cancel();
        drop(connections);
        let channel = self.channel.clone();
        let fence = self.fence.clone();
        let connection = self.connection;
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            fence.revoke();
            return;
        };
        runtime.spawn(async move {
            if !matches!(
                tokio::time::timeout(
                    Duration::from_millis(250),
                    channel.send(&Parent::Close { connection }, None)
                )
                .await,
                Ok(Ok(()))
            ) {
                fence.revoke();
            }
        });
    }
}
