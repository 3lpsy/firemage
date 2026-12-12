use super::{
    flow::Flow,
    guest_io::{INPUT_QUEUE, frames, write_message, write_queued},
    opening::{Readiness, opening},
    relay_io::{forward, last_frame, send, validate_input},
};
use crate::App;
use anyhow::Context;
use axum::extract::ws::{Message, WebSocket};
use firemage_guest_protocol::{ClientMessage, ServerMessage};
use firemage_wire::ShellAttachRequest;
use futures_util::StreamExt;
use std::time::Duration;
use tokio::{
    sync::mpsc::{self, error::TrySendError},
    task::JoinSet,
};

pub(super) async fn run(
    mut socket: WebSocket,
    app: App,
    row: firemage_orm::vms::Model,
    credential: firemage_orm::credentials::Model,
    request: ShellAttachRequest,
    _permit: tokio::sync::OwnedSemaphorePermit,
) {
    let started = std::time::Instant::now();
    tracing::info!("shell session opened");
    let result = relay(&mut socket, &app, &row, &credential, &request).await;
    let elapsed_ms = started.elapsed().as_millis() as u64;
    match &result {
        Ok(()) => tracing::info!(elapsed_ms, "shell session closed"),
        // Logged first: the client may already be gone and never see the error frame.
        Err(error) => {
            tracing::warn!(elapsed_ms, error = %format_args!("{error:#}"), "shell session failed")
        }
    }
    if let Err(error) = result {
        let _ = send(
            &mut socket,
            &ServerMessage::Error {
                message: error.to_string(),
            },
        )
        .await;
    }
    let _ = tokio::time::timeout(Duration::from_secs(2), close(&mut socket)).await;
}

// Sends Close, then reads until the client's reply: dropping the socket with client frames
// unread would reset the connection and could discard the final frames before they are read.
async fn close(socket: &mut WebSocket) {
    if socket.send(Message::Close(None)).await.is_err() {
        return;
    }
    while let Some(Ok(message)) = socket.recv().await {
        if matches!(message, Message::Close(_)) {
            break;
        }
    }
}

async fn relay(
    socket: &mut WebSocket,
    app: &App,
    row: &firemage_orm::vms::Model,
    credential: &firemage_orm::credentials::Model,
    request: &ShellAttachRequest,
) -> anyhow::Result<()> {
    let mut flow = Flow::new(
        socket
            .protocol()
            .is_some_and(|protocol| protocol == super::flow::PROTOCOL),
    );
    if let Some(greeting) = flow.greeting() {
        send(socket, &greeting).await?;
    }
    let target = request.target();
    let (stream, spec, added) = app
        .runtime
        .connect_shell(&row.owner_id, &row.id, &target)
        .await?;
    // Resolved against the locked spec and added sessions, so edits apply from the next connection.
    let terminal = spec.web_terminal.context("Web Terminal is disabled")?;
    let opening = opening(request, terminal.launch(request, &added)?);
    let mut readiness = Readiness::new(&opening);
    let (read, mut write) = stream.into_split();
    write_message(&mut write, &opening, Duration::from_secs(5)).await?;
    let mut incoming = Box::pin(frames(read));
    // Dropping the set aborts the writer, which closes the guest stream.
    let mut writer = JoinSet::new();
    let (to_guest, queue) = mpsc::channel(INPUT_QUEUE);
    let (completed, mut completions) = mpsc::channel(INPUT_QUEUE);
    writer.spawn(write_queued(
        write,
        queue,
        flow.is_enabled().then_some(completed),
    ));
    // A client frame the full queue has not taken; the client is not read meanwhile.
    let mut pending: Option<ClientMessage> = None;
    let mut is_close_queued = false;
    let opened = std::time::Instant::now();
    let mut last_client_frame = opened;
    let mut heartbeat = tokio::time::interval(Duration::from_secs(1));
    let mut keepalive = tokio::time::interval(Duration::from_secs(30));
    loop {
        tokio::select! {
            frame = incoming.next(), if flow.is_output_ready() => {
                let Some(frame) = frame else { break; };
                if forward(socket, &mut readiness, frame?, &mut flow).await? { break; }
            }
            frame = socket.recv(), if pending.is_none() => {
                let Some(frame) = frame else { break; };
                last_client_frame = std::time::Instant::now();
                match frame? {
                    Message::Text(text) => {
                        let Some(message) = flow.receive(&text)? else { continue; };
                        validate_input(&message, target.is_persistent())?;
                        let is_close = matches!(message, ClientMessage::Close);
                        match to_guest.try_send(message) {
                            Ok(()) => is_close_queued = is_close,
                            Err(TrySendError::Full(message)) => {
                                anyhow::ensure!(!flow.is_enabled(), "shell input window exceeded");
                                pending = Some(message);
                            },
                            Err(TrySendError::Closed(_)) => {
                                let error = writer_error(&mut writer).await;
                                return last_frame(socket, &mut readiness, &mut incoming, error, &mut flow).await;
                            }
                        }
                        if is_close { break; }
                    }
                    Message::Close(_) => break,
                    Message::Ping(_) | Message::Pong(_) => {},
                    Message::Binary(_) => anyhow::bail!("shell connections expect JSON text frames"),
                }
            }
            slot = to_guest.reserve(), if pending.is_some() => {
                let Ok(slot) = slot else {
                    let error = writer_error(&mut writer).await;
                    return last_frame(socket, &mut readiness, &mut incoming, error, &mut flow).await;
                };
                slot.send(pending.take().context("guest shell frame missing from the writer queue")?);
                last_client_frame = std::time::Instant::now();
            }
            Some(()) = completions.recv(), if flow.is_enabled() => {
                send(socket, &flow.completed()).await?;
            }
            Some(ended) = writer.join_next() => {
                return last_frame(socket, &mut readiness, &mut incoming, ended_error(ended), &mut flow).await;
            }
            _ = keepalive.tick() => {
                tokio::time::timeout(Duration::from_secs(5), socket.send(Message::Ping(Vec::new().into()))).await??;
            }
            _ = heartbeat.tick() => {
                anyhow::ensure!(readiness.is_ready() || opened.elapsed() < Duration::from_secs(10), "guest shell did not become ready");
                // The client is not read while input waits for the guest; the writer bounds that.
                anyhow::ensure!(pending.is_some() || last_client_frame.elapsed() < Duration::from_secs(90), "shell client stopped responding");
                let (user, current) = firemage_queries::authenticate_id(&app.runtime.reads, &credential.id).await?.context("shell session authorization expired")?;
                anyhow::ensure!(user.admin && current.id == credential.id, "shell session authorization expired");
                let current = firemage_queries::vm(&app.runtime.reads, &row.owner_id, &row.id).await?;
                anyhow::ensure!(current.pid == row.pid && current.process_start == row.process_start,
                    "VM process changed; reconnect the shell");
                app.runtime.ensure_shell_access(&row.owner_id, &row.id, &target).await?;
            }
        }
    }
    drop(completions);
    // `Close` ends an ephemeral shell and only detaches a named one; dropping the stream does too.
    let close = async {
        if is_close_queued || to_guest.send(ClientMessage::Close).await.is_ok() {
            drop(to_guest);
            writer.join_next().await;
        }
    };
    let _ = tokio::time::timeout(Duration::from_secs(5), close).await;
    Ok(())
}

// Why the writer stopped taking frames.
async fn writer_error(writer: &mut JoinSet<anyhow::Result<()>>) -> anyhow::Error {
    match writer.join_next().await {
        Some(ended) => ended_error(ended),
        None => anyhow::anyhow!("guest shell input ended"),
    }
}

fn ended_error(ended: Result<anyhow::Result<()>, tokio::task::JoinError>) -> anyhow::Error {
    match ended {
        Ok(Err(error)) => error,
        Ok(Ok(())) => anyhow::anyhow!("guest shell input ended"),
        Err(error) => error.into(),
    }
}
