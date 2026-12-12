use crate::{channel::Channel, message::Worker};
use firemage_hardware_bluetooth::{
    BluetoothBroker, BluetoothFuture, BluetoothReply, BluetoothRequest,
};
use std::{
    collections::BTreeMap,
    os::fd::AsRawFd,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};
use tokio::sync::oneshot;

type Reply = Result<Vec<u8>, firemage_hardware_bluetooth::BluetoothFailure>;

#[derive(Default)]
pub(super) struct Pending {
    next: AtomicU64,
    replies: Mutex<BTreeMap<u64, oneshot::Sender<Reply>>>,
}
impl Pending {
    pub fn reply(
        &self,
        request: u64,
        bytes: Result<Vec<u8>, firemage_hardware_bluetooth::BluetoothFailure>,
    ) -> anyhow::Result<()> {
        if let Some(send) = self
            .replies
            .lock()
            .map_err(|_| anyhow::anyhow!("hardware replies unavailable"))?
            .remove(&request)
        {
            let _ = send.send(bytes);
        }
        Ok(())
    }
}
pub(super) struct Proxy {
    pub channel: Arc<Channel>,
    pub pending: Arc<Pending>,
}
impl BluetoothBroker for Proxy {
    fn denied(&self) {
        let _ = self.channel.try_send(&Worker::Denied { connection: 0 });
    }

    fn request(&self, operation: BluetoothRequest) -> BluetoothFuture<'_> {
        Box::pin(async move {
            let request = self
                .pending
                .next
                .fetch_add(1, Ordering::Relaxed)
                .checked_add(1)
                .ok_or_else(|| anyhow::anyhow!("hardware request IDs exhausted"))?;
            let (send, receive) = oneshot::channel();
            {
                let mut replies = self
                    .pending
                    .replies
                    .lock()
                    .map_err(|_| anyhow::anyhow!("hardware replies unavailable"))?;
                anyhow::ensure!(replies.len() < 64, "hardware pending limit exceeded");
                replies.insert(request, send);
            }
            let _guard = Guard {
                pending: self.pending.clone(),
                request,
            };
            let bytes = serde_json::to_vec(&operation)?;
            let (payload, length) = crate::payload::seal_bytes(&bytes)?;
            self.channel
                .send(
                    &Worker::BluetoothRequest { request, length },
                    Some(payload.as_raw_fd()),
                )
                .await?;
            let bytes = receive.await??;
            Ok(serde_json::from_slice::<BluetoothReply>(&bytes)?)
        })
    }
}
struct Guard {
    pending: Arc<Pending>,
    request: u64,
}
impl Drop for Guard {
    fn drop(&mut self) {
        self.pending
            .replies
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.request);
    }
}
