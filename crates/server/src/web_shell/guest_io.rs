use firemage_guest_protocol::{ClientMessage, MAX_FRAME_BYTES, ServerMessage};
use futures_util::Stream;
use std::time::Duration;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, ReadHalf, WriteHalf},
    sync::mpsc,
};

/// Guest frames as a stream; it retains an in-progress frame across the relay's select branches.
pub(super) fn frames(
    read: ReadHalf<firemage_runtime::ShellConnection>,
) -> impl Stream<Item = anyhow::Result<ServerMessage>> {
    futures_util::stream::try_unfold(read, |mut read| async move {
        let length = read.read_u32().await? as usize;
        anyhow::ensure!(
            (1..=MAX_FRAME_BYTES).contains(&length),
            "invalid guest shell frame size"
        );
        let mut bytes = vec![0; length];
        tokio::time::timeout(Duration::from_secs(5), read.read_exact(&mut bytes)).await??;
        let message: ServerMessage = serde_json::from_slice(&bytes)?;
        anyhow::Ok(Some((message, read)))
    })
}

/// Frames queued for the guest; legacy clients pause reads, credited clients pause sending.
pub(super) const INPUT_QUEUE: usize = 8;
/// The guest pauses reading while its program is behind; taking no bytes of a frame for this
/// long ends the relay.
const INPUT_STALL: Duration = Duration::from_secs(90);

/// Writes client frames to the guest in order until the queue closes, on its own task so the
/// relay keeps forwarding output while the guest holds input back.
pub(super) async fn write_queued(
    mut write: WriteHalf<firemage_runtime::ShellConnection>,
    mut queue: mpsc::Receiver<ClientMessage>,
    completed: Option<mpsc::Sender<()>>,
) -> anyhow::Result<()> {
    while let Some(message) = queue.recv().await {
        write_message(&mut write, &message, INPUT_STALL).await?;
        if let Some(completed) = &completed {
            completed.send(()).await?;
        }
    }
    Ok(())
}

/// Writes one frame; `stall` bounds each wait for the guest to take more bytes, not the frame.
pub(super) async fn write_message(
    write: &mut WriteHalf<firemage_runtime::ShellConnection>,
    message: &ClientMessage,
    stall: Duration,
) -> anyhow::Result<()> {
    let mut bytes = Vec::new();
    firemage_guest_protocol::write_frame(&mut bytes, message)?;
    let mut written = 0;
    while written < bytes.len() {
        match tokio::time::timeout(stall, write.write(&bytes[written..])).await {
            Err(_) => anyhow::bail!("guest shell took no input for {} s", stall.as_secs()),
            Ok(Ok(0)) => anyhow::bail!("guest shell closed its input"),
            Ok(Ok(count)) => written += count,
            Ok(Err(error)) => anyhow::bail!("writing to the guest shell failed: {error}"),
        }
    }
    Ok(())
}
