use crate::{
    channel::Channel,
    message::{ReplyKind, Worker},
};
use firemage_hardware_usbmuxd::{
    UsbmuxdBroker, UsbmuxdFuture, UsbmuxdReply, UsbmuxdRequest, plist::Value,
};
use std::{
    collections::BTreeMap,
    os::fd::OwnedFd,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};
use tokio::sync::{mpsc, oneshot};

type PendingReply = oneshot::Sender<(ReplyKind, Option<OwnedFd>)>;
#[derive(Default)]
pub struct Pending {
    next: AtomicU64,
    replies: Mutex<BTreeMap<u64, PendingReply>>,
    events: Mutex<BTreeMap<u64, mpsc::Sender<Value>>>,
}
impl Pending {
    pub fn reply(&self, request: u64, kind: ReplyKind, fd: Option<OwnedFd>) -> anyhow::Result<()> {
        if let Some(reply) = self
            .replies
            .lock()
            .map_err(|_| anyhow::anyhow!("hardware replies unavailable"))?
            .remove(&request)
        {
            let _ = reply.send((kind, fd));
        }
        Ok(())
    }
    pub fn event(&self, connection: u64, length: u32, fd: OwnedFd) -> anyhow::Result<()> {
        let value = crate::payload::read(fd, length)?;
        let events = self
            .events
            .lock()
            .map_err(|_| anyhow::anyhow!("hardware events unavailable"))?;
        let Some(sender) = events.get(&connection) else {
            return Ok(());
        };
        sender
            .try_send(value)
            .map_err(|_| anyhow::anyhow!("hardware event queue full"))
    }
    pub fn close(&self, connection: u64) {
        self.events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&connection);
    }
}

pub struct Proxy {
    pub connection: u64,
    pub channel: Arc<Channel>,
    pub pending: Arc<Pending>,
}
impl UsbmuxdBroker for Proxy {
    fn request(&self, operation: UsbmuxdRequest) -> UsbmuxdFuture<'_> {
        Box::pin(async move {
            let request = self
                .pending
                .next
                .fetch_add(1, Ordering::Relaxed)
                .checked_add(1)
                .ok_or_else(|| anyhow::anyhow!("hardware request identifiers exhausted"))?;
            let (send, receive) = oneshot::channel();
            {
                let mut pending = self
                    .pending
                    .replies
                    .lock()
                    .map_err(|_| anyhow::anyhow!("hardware replies unavailable"))?;
                anyhow::ensure!(pending.len() < 64, "hardware request capacity exceeded");
                pending.insert(request, send);
            }
            let _guard = RequestGuard {
                pending: self.pending.clone(),
                request,
            };
            let mut events = if operation == UsbmuxdRequest::Listen {
                let (send, receive) = mpsc::channel(32);
                self.pending
                    .events
                    .lock()
                    .map_err(|_| anyhow::anyhow!("hardware events unavailable"))?
                    .insert(self.connection, send);
                Some(receive)
            } else {
                None
            };
            self.channel
                .send(
                    &Worker::Request {
                        connection: self.connection,
                        request,
                        operation,
                    },
                    None,
                )
                .await?;
            let (reply, fd) = receive.await?;
            match (reply, fd) {
                (ReplyKind::Value { length }, Some(fd)) => {
                    Ok(UsbmuxdReply::Value(crate::payload::read(fd, length)?))
                }
                (ReplyKind::Listen { length }, Some(fd)) => {
                    let Value::Array(initial) = crate::payload::read(fd, length)? else {
                        anyhow::bail!("invalid usbmuxd initial observations");
                    };
                    Ok(UsbmuxdReply::Listening {
                        initial,
                        events: events
                            .take()
                            .ok_or_else(|| anyhow::anyhow!("unsolicited usbmuxd subscription"))?,
                    })
                }
                (ReplyKind::Connected, Some(fd)) => {
                    let stream = std::os::unix::net::UnixStream::from(fd);
                    stream.set_nonblocking(true)?;
                    Ok(UsbmuxdReply::Connected(Box::new(
                        tokio::net::UnixStream::from_std(stream)?,
                    )))
                }
                (ReplyKind::Denied, None) => anyhow::bail!("hardware operation denied"),
                _ => anyhow::bail!("invalid hardware response"),
            }
        })
    }
    fn denied(&self) {
        let _ = self.channel.try_send(&Worker::Denied {
            connection: self.connection,
        });
    }
}

struct RequestGuard {
    pending: Arc<Pending>,
    request: u64,
}
impl Drop for RequestGuard {
    fn drop(&mut self) {
        self.pending
            .replies
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.request);
    }
}
