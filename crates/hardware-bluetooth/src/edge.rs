use crate::{BusFrame, BusPolicy, authenticate};
use anyhow::Result;
use tokio::{
    io::{AsyncRead, AsyncWrite, AsyncWriteExt, BufReader},
    sync::mpsc,
};
use tokio_util::sync::CancellationToken;

/// Each guest gets an anonymous private-bus connection and a bounded, filtered message stream.
pub async fn serve_edge<G>(
    guest: G,
    private: tokio::net::UnixStream,
    frontend: &str,
    cancel: CancellationToken,
) -> Result<(u64, u64)>
where
    G: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    serve_edge_observed(guest, private, frontend, cancel, None).await
}

pub async fn serve_edge_observed<G>(
    guest: G,
    private: tokio::net::UnixStream,
    frontend: &str,
    cancel: CancellationToken,
    observer: Option<std::sync::Arc<dyn crate::BluetoothBroker>>,
) -> Result<(u64, u64)>
where
    G: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let mut guest = BufReader::new(guest);
    let mut private = BufReader::new(private);
    authenticate(&mut guest, &mut private).await?;
    let (guest_read, mut guest_write) = tokio::io::split(guest);
    let (private_read, mut private_write) = tokio::io::split(private);
    let (guest_task, mut requests) = reader(guest_read);
    let (private_task, mut replies) = reader(private_read);
    let mut policy = BusPolicy::new(frontend)?;
    let mut counts = (0u64, 0u64);
    let mut denied = 0u32;
    let result = async {
        loop {
            tokio::select! {
                biased;
                _ = cancel.cancelled() => break,
                frame = requests.recv() => {
                    let Some(frame) = frame else { break; };
                    let frame = frame?;
                    match policy.guest(&frame) {
                        Ok(bytes) => {
                            write(&mut private_write, &bytes).await?;
                            counts.0 = counts.0.saturating_add(bytes.len() as u64);
                        }
                        Err(_) => {
                            if let Some(observer) = &observer { observer.denied(); }
                            denied += 1;
                            anyhow::ensure!(denied <= 128, "Bluetooth denial limit exceeded");
                            let reply = zbus::Message::error(&frame.header()?, "org.bluez.Error.NotSupported")?
                                .sender(frontend)?.build(&("Operation unavailable",))?;
                            write(&mut guest_write, reply.data().bytes()).await?;
                        }
                    }
                }
                frame = replies.recv() => {
                    let Some(frame) = frame else { break; };
                    let frame = frame?;
                    policy.reply(&frame)?;
                    write(&mut guest_write, frame.data.bytes()).await?;
                    counts.1 = counts.1.saturating_add(frame.data.len() as u64);
                }
            }
        }
        anyhow::Ok(counts)
    }.await;
    guest_task.abort();
    private_task.abort();
    let _ = guest_task.await;
    let _ = private_task.await;
    result
}
fn reader<R: AsyncRead + Unpin + Send + 'static>(
    mut stream: R,
) -> (
    tokio::task::JoinHandle<()>,
    mpsc::Receiver<Result<BusFrame>>,
) {
    let (send, receive) = mpsc::channel(4);
    let task = tokio::spawn(async move {
        loop {
            let frame = BusFrame::read(&mut stream).await;
            let failed = frame.is_err();
            if send.send(frame).await.is_err() || failed {
                break;
            }
        }
    });
    (task, receive)
}
async fn write<W: AsyncWrite + Unpin>(stream: &mut W, bytes: &[u8]) -> Result<()> {
    tokio::time::timeout(std::time::Duration::from_secs(5), stream.write_all(bytes)).await??;
    Ok(())
}
