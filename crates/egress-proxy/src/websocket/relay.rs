use crate::{
    http::Context,
    sink::{ProxyEvent, now_ms},
};
use firemage_wire::{WebSocketSession, WebSocketState, WebSocketTermination};
use hyper::upgrade::OnUpgrade;
use hyper_util::rt::TokioIo;
use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

struct Progress {
    incoming: AtomicU64,
    outgoing: AtomicU64,
    last_ms: AtomicU64,
    started: Instant,
}
pub(crate) fn spawn(
    guest: OnUpgrade,
    upstream: OnUpgrade,
    context: Arc<Context>,
    mut event: ProxyEvent,
    idle: Duration,
    deadline: tokio::time::Instant,
) {
    event.status = Some(101);
    event.bytes_in = 0;
    event.bytes_out = 0;
    let mut session = WebSocketSession {
        session_id: uuid::Uuid::new_v4().to_string(),
        state: WebSocketState::Open,
        revision: 1,
        started_at_ms: now_ms(),
        updated_at_ms: now_ms(),
        termination: None,
    };
    event.at_ms = session.started_at_ms;
    set_session(&mut event, &session);
    let sink = context.sink.websocket(event.clone());
    context.tasks.clone().spawn(async move {
        let progress = Arc::new(Progress {
            incoming: AtomicU64::new(0),
            outgoing: AtomicU64::new(0),
            last_ms: AtomicU64::new(0),
            started: Instant::now(),
        });
        let connected = async {
            Ok::<_, anyhow::Error>((TokioIo::new(guest.await?), TokioIo::new(upstream.await?)))
        };
        let streams = tokio::select! {
            _ = context.cancel.cancelled() => Err(WebSocketTermination::Cancelled),
            result = tokio::time::timeout_at(deadline, connected) => match result {
                Ok(Ok(streams)) => Ok(streams),
                _ => Err(WebSocketTermination::IoError),
            }
        };
        let termination = match streams {
            Err(reason) => reason,
            Ok((guest, upstream)) => {
                let (guest_read, guest_write) = tokio::io::split(guest);
                let (upstream_read, upstream_write) = tokio::io::split(upstream);
                let outgoing = pump(guest_read, upstream_write, &progress.outgoing, &progress);
                let incoming = pump(upstream_read, guest_write, &progress.incoming, &progress);
                tokio::pin!(outgoing, incoming);
                let mut tick = tokio::time::interval(Duration::from_secs(1));
                loop {
                    tokio::select! {
                        _ = context.cancel.cancelled() => break WebSocketTermination::Cancelled,
                        result = &mut outgoing => break if result.is_ok() {
                            WebSocketTermination::PeerEof
                        } else {
                            WebSocketTermination::IoError
                        },
                        result = &mut incoming => break if result.is_ok() {
                            WebSocketTermination::PeerEof
                        } else {
                            WebSocketTermination::IoError
                        },
                        _ = tick.tick() => {
                            let elapsed = progress.started.elapsed().as_millis() as u64;
                            let inactive = elapsed.saturating_sub(progress.last_ms.load(Ordering::Relaxed));
                            if inactive >= idle.as_millis() as u64 {
                                break WebSocketTermination::IdleTimeout;
                            }
                            snapshot(&mut event, &mut session, &progress);
                            sink.update(event.clone());
                        }
                    }
                }
            }
        };
        session.state = WebSocketState::Closed;
        session.termination = Some(termination);
        snapshot(&mut event, &mut session, &progress);
        sink.update(event);
    });
}
fn set_session(event: &mut ProxyEvent, session: &WebSocketSession) {
    let detail = event.detail.get_or_insert_with(|| serde_json::json!({}));
    detail["protocol"] = serde_json::json!("websocket");
    match serde_json::to_value(session) {
        Ok(value) => detail["websocket"] = value,
        Err(error) => {
            tracing::warn!(vm = %event.vm, %error, "could not serialize WebSocket capture")
        }
    }
}
fn snapshot(event: &mut ProxyEvent, session: &mut WebSocketSession, progress: &Progress) {
    session.revision += 1;
    session.updated_at_ms = now_ms().max(session.updated_at_ms);
    event.bytes_in = progress.incoming.load(Ordering::Relaxed);
    event.bytes_out = progress.outgoing.load(Ordering::Relaxed);
    event.duration_ms = progress.started.elapsed().as_millis() as u64;
    set_session(event, session);
}
async fn pump<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    mut reader: R,
    mut writer: W,
    count: &AtomicU64,
    progress: &Progress,
) -> std::io::Result<()> {
    let mut buffer = [0u8; 16384];
    loop {
        let size = reader.read(&mut buffer).await?;
        if size == 0 {
            return Ok(());
        }
        progress.last_ms.store(
            progress.started.elapsed().as_millis() as u64,
            Ordering::Relaxed,
        );
        let mut offset = 0;
        while offset < size {
            let written = writer.write(&buffer[offset..size]).await?;
            if written == 0 {
                return Err(std::io::ErrorKind::WriteZero.into());
            }
            offset += written;
            count.fetch_add(written as u64, Ordering::Relaxed);
            progress.last_ms.store(
                progress.started.elapsed().as_millis() as u64,
                Ordering::Relaxed,
            );
        }
        writer.flush().await?;
    }
}

#[cfg(test)]
mod tests;
