use crate::{
    channel::Channel,
    message::{Parent, ReplyKind},
};
use anyhow::Result;
use firemage_hardware_usbmuxd::{UsbmuxdBroker, UsbmuxdReply, UsbmuxdRequest, plist::Value};
use std::{os::fd::AsRawFd, sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;

pub async fn request(
    channel: Arc<Channel>,
    broker: Arc<dyn UsbmuxdBroker>,
    connection: u64,
    request: u64,
    operation: UsbmuxdRequest,
    cancel: CancellationToken,
) -> Result<()> {
    let response = tokio::time::timeout(Duration::from_secs(10), broker.request(operation)).await;
    if cancel.is_cancelled() {
        return Ok(());
    }
    let operation = async {
        match response {
            Ok(Ok(UsbmuxdReply::Value(value))) => {
                send_value(&channel, request, &value, false).await
            }
            Ok(Ok(UsbmuxdReply::Listening {
                initial,
                mut events,
            })) => {
                send_value(&channel, request, &Value::Array(initial), true).await?;
                while let Some(value) = events.recv().await {
                    let (payload, length) = crate::payload::seal(&value)?;
                    tokio::time::timeout(
                        Duration::from_secs(5),
                        channel.send(
                            &Parent::Event { connection, length },
                            Some(payload.as_raw_fd()),
                        ),
                    )
                    .await??;
                }
                Ok(())
            }
            Ok(Ok(UsbmuxdReply::Connected(mut stream))) => {
                let (parent, worker) = std::os::unix::net::UnixStream::pair()?;
                parent.set_nonblocking(true)?;
                let mut parent = tokio::net::UnixStream::from_std(parent)?;
                tokio::time::timeout(
                    Duration::from_secs(5),
                    channel.send(
                        &Parent::Reply {
                            request,
                            kind: ReplyKind::Connected,
                        },
                        Some(worker.as_raw_fd()),
                    ),
                )
                .await??;
                drop(worker);
                tokio::io::copy_bidirectional(&mut parent, &mut stream).await?;
                Ok(())
            }
            _ => {
                channel
                    .send(
                        &Parent::Reply {
                            request,
                            kind: ReplyKind::Denied,
                        },
                        None,
                    )
                    .await?;
                Ok(())
            }
        }
    };
    tokio::select! { biased; _ = cancel.cancelled() => Ok(()), result = operation => result }
}
async fn send_value(channel: &Channel, request: u64, value: &Value, listen: bool) -> Result<()> {
    let (payload, length) = crate::payload::seal(value)?;
    let kind = if listen {
        ReplyKind::Listen { length }
    } else {
        ReplyKind::Value { length }
    };
    tokio::time::timeout(
        Duration::from_secs(5),
        channel.send(&Parent::Reply { request, kind }, Some(payload.as_raw_fd())),
    )
    .await??;
    Ok(())
}
