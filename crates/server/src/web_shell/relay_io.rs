use super::{
    flow::Flow,
    opening::{Readiness, is_final},
};
use axum::extract::ws::{Message, WebSocket};
use firemage_guest_protocol::{ClientMessage, ServerMessage};
use futures_util::{Stream, StreamExt};
use std::time::Duration;

/// How long a failed guest write waits for the guest's final frame.
const LAST_FRAME: Duration = Duration::from_secs(1);

/// Checks a guest frame and sends it to the client; `true` when it was the last one.
pub(super) async fn forward(
    socket: &mut WebSocket,
    readiness: &mut Readiness,
    frame: ServerMessage,
    flow: &mut Flow,
) -> anyhow::Result<bool> {
    let frame = readiness.check(frame)?;
    flow.output(&frame)?;
    send(socket, &frame).await?;
    Ok(is_final(&frame))
}

/// A guest closes its socket right after `Exit` or `Detached`, which can fail a write first.
/// Forwards what it still sent for up to `LAST_FRAME`, and reports `error` only without a final.
pub(super) async fn last_frame(
    socket: &mut WebSocket,
    readiness: &mut Readiness,
    incoming: &mut (impl Stream<Item = anyhow::Result<ServerMessage>> + Unpin),
    error: anyhow::Error,
    flow: &mut Flow,
) -> anyhow::Result<()> {
    let drain = async {
        loop {
            tokio::select! {
                frame = incoming.next(), if flow.is_output_ready() => {
                    let Some(Ok(frame)) = frame else { return Ok(false); };
                    if forward(socket, readiness, frame, flow).await? { return anyhow::Ok(true); }
                }
                frame = socket.recv(), if flow.is_enabled() => {
                    match frame {
                        Some(Ok(Message::Text(text))) => { flow.receive(&text)?; }
                        Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                        _ => return Ok(false),
                    }
                }
            }
        }
    };
    match tokio::time::timeout(LAST_FRAME, drain).await {
        Ok(Ok(true)) => Ok(()),
        Ok(Err(forwarding)) => Err(forwarding),
        _ => Err(error),
    }
}

/// Clients send input, resize, close, and `Detach` on a named session or `main` only.
pub(super) fn validate_input(message: &ClientMessage, is_named: bool) -> anyhow::Result<()> {
    match message {
        ClientMessage::Open { .. }
        | ClientMessage::Attach { .. }
        | ClientMessage::List { .. }
        | ClientMessage::Kill { .. } => {
            anyhow::bail!("the server opens the shell; clients send input, resize or close")
        }
        ClientMessage::Detach => anyhow::ensure!(is_named, "only named sessions can detach"),
        ClientMessage::Input { data } => {
            firemage_guest_protocol::decode_data(data)?;
        }
        ClientMessage::Resize { rows, cols } => {
            firemage_guest_protocol::validate_size(*rows, *cols)?
        }
        ClientMessage::Close => (),
    }
    Ok(())
}
pub(super) async fn send(
    socket: &mut WebSocket,
    message: &impl serde::Serialize,
) -> anyhow::Result<()> {
    tokio::time::timeout(
        Duration::from_secs(5),
        socket.send(Message::Text(serde_json::to_string(message)?.into())),
    )
    .await??;
    Ok(())
}
