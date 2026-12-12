use super::{ListenerKey, Shared, connection::connection};
use nix::errno::Errno;
use std::{io, sync::Arc, time::Duration};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;
use tracing::Instrument;

/// What the accept loop does after a failed `accept`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum AcceptFailure {
    /// A connection-level failure; accept the next one right away.
    Retry,
    /// Out of descriptors or memory; wait for some to free up.
    Backoff,
    /// The listening socket itself is unusable and must be bound again.
    Rebind,
}

pub(crate) fn classify(error: &io::Error) -> AcceptFailure {
    let errno = error.raw_os_error().map(Errno::from_raw);
    match errno {
        Some(Errno::EBADF | Errno::EINVAL | Errno::ENOTSOCK | Errno::EFAULT) => {
            AcceptFailure::Rebind
        }
        Some(
            Errno::ECONNABORTED | Errno::ECONNRESET | Errno::EINTR | Errno::EAGAIN | Errno::EPROTO,
        ) => AcceptFailure::Retry,
        _ => AcceptFailure::Backoff,
    }
}

const BACKOFF: Duration = Duration::from_millis(100);
const REBIND_EVERY: Duration = Duration::from_secs(1);

/// Serves one shared gateway port until cancelled; accept errors never end it.
pub(super) async fn listen(
    mut listener: TcpListener,
    key: ListenerKey,
    shared: Arc<Shared>,
    cancel: CancellationToken,
) {
    let mut failing = None;
    loop {
        let accepted = tokio::select! { _ = cancel.cancelled() => break, accepted = listener.accept() => accepted };
        let (stream, peer) = match accepted {
            Ok(accepted) => {
                failing = None;
                accepted
            }
            Err(error) => {
                // Logged when the failure kind changes, not on every retry.
                if failing != Some(error.kind()) {
                    tracing::warn!(port = key.port(), %error, "egress accept failed");
                    failing = Some(error.kind());
                }
                match classify(&error) {
                    AcceptFailure::Retry => {}
                    AcceptFailure::Backoff => {
                        tokio::select! { _ = cancel.cancelled() => break, _ = tokio::time::sleep(BACKOFF) => {} }
                    }
                    AcceptFailure::Rebind => {
                        drop(listener);
                        let Some(bound) = rebind(key, &cancel).await else {
                            break;
                        };
                        listener = bound;
                    }
                }
                continue;
            }
        };
        let state = shared.state.read().await;
        let entry = state
            .registrations
            .iter()
            .find(|(_, v)| {
                v.identity
                    .pairs()
                    .iter()
                    .any(|pair| pair.guest() == peer.ip() && pair.gateway() == key.ip())
                    && v.ports().contains(&key.port())
            })
            .map(|(id, v)| (id.clone(), v.clone()));
        if let Some((vm, entry)) = entry
            && let Ok(permit) = entry.connections.clone().try_acquire_owned()
        {
            let tasks = entry
                .brokers
                .iter()
                .find(|route| route.port == key.port())
                .map(|route| route.tasks.clone())
                .unwrap_or_else(|| entry.tasks.clone());
            // Each guest connection's events belong to its VM's log.
            let span =
                tracing::info_span!("vm", vm = %vm, log_source = "egress", port = key.port());
            tasks.spawn(
                connection(stream, key.port(), vm, entry, shared.clone(), permit).instrument(span),
            );
        }
    }
}

async fn rebind(key: ListenerKey, cancel: &CancellationToken) -> Option<TcpListener> {
    loop {
        if let Ok(listener) = super::sockets::bind(key) {
            return Some(listener);
        }
        tokio::select! { _ = cancel.cancelled() => return None, _ = tokio::time::sleep(REBIND_EVERY) => {} }
    }
}
