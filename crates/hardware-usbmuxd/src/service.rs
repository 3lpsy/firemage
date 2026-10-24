use crate::{Frame, MAX_REQUEST, UsbmuxdRequest, plist::Value};
use anyhow::Result;
use std::{future::Future, pin::Pin, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    sync::mpsc,
};
use tokio_util::sync::CancellationToken;

pub trait UsbmuxdStream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> UsbmuxdStream for T {}
pub type Stream = Box<dyn UsbmuxdStream>;
pub enum UsbmuxdReply {
    Value(Value),
    Connected(Stream),
    Listening {
        initial: Vec<Value>,
        events: mpsc::Receiver<Value>,
    },
}
pub type UsbmuxdFuture<'a> = Pin<Box<dyn Future<Output = Result<UsbmuxdReply>> + Send + 'a>>;

/// Implementations resolve typed requests against host-owned grants on every operation.
pub trait UsbmuxdBroker: Send + Sync {
    fn request(&self, request: UsbmuxdRequest) -> UsbmuxdFuture<'_>;
    fn denied(&self);
}

pub async fn serve(
    mut stream: Stream,
    broker: Arc<dyn UsbmuxdBroker>,
    cancel: CancellationToken,
) -> Result<(u64, u64)> {
    let operation = async {
        loop {
            let frame = tokio::time::timeout(
                Duration::from_secs(5),
                Frame::read(&mut stream, MAX_REQUEST),
            )
            .await??;
            let request = match UsbmuxdRequest::parse(&frame.value) {
                Ok(request) => request,
                Err(_) => {
                    broker.denied();
                    write(&mut stream, Frame::result(frame.tag, 1)).await?;
                    return Ok((0, 0));
                }
            };
            let reply = match tokio::time::timeout(Duration::from_secs(10), broker.request(request))
                .await?
            {
                Ok(reply) => reply,
                Err(_) => {
                    write(&mut stream, Frame::result(frame.tag, 2)).await?;
                    continue;
                }
            };
            match reply {
                UsbmuxdReply::Value(value) => {
                    write(
                        &mut stream,
                        Frame {
                            tag: frame.tag,
                            value,
                        },
                    )
                    .await?
                }
                UsbmuxdReply::Connected(mut upstream) => {
                    write(&mut stream, Frame::result(frame.tag, 0)).await?;
                    return Ok(tokio::io::copy_bidirectional(&mut stream, &mut upstream).await?);
                }
                UsbmuxdReply::Listening {
                    initial,
                    mut events,
                } => {
                    write(&mut stream, Frame::result(frame.tag, 0)).await?;
                    for value in initial {
                        write(&mut stream, Frame { tag: 0, value }).await?;
                    }
                    while let Some(value) = events.recv().await {
                        write(&mut stream, Frame { tag: 0, value }).await?;
                    }
                    return Ok((0, 0));
                }
            }
        }
    };
    tokio::select! {
        biased;
        _ = cancel.cancelled() => Ok((0, 0)),
        result = operation => result,
    }
}

async fn write(stream: &mut Stream, frame: Frame) -> Result<()> {
    tokio::time::timeout(Duration::from_secs(5), frame.write(stream)).await??;
    Ok(())
}
