use super::lease::{ensure_current, next_epoch};
use crate::{App, error::Result, identity::Identity};
use axum::{
    extract::{
        Path, Query, State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    http::HeaderMap,
    response::Response,
};
use std::{collections::HashMap, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::{Mutex, Semaphore, oneshot},
};

type SourceLeases = HashMap<String, (u64, oneshot::Sender<()>)>;

/// The client's directory identity, and whether to start over from a different directory.
#[derive(serde::Deserialize)]
pub struct SourceQuery {
    identity: Option<String>,
    #[serde(default)]
    rebind: bool,
    revision: Option<u64>,
}

#[derive(Clone)]
pub(crate) struct RemoteMounts {
    pub(super) leases: Arc<Mutex<SourceLeases>>,
    capacity: Arc<Semaphore>,
}
impl Default for RemoteMounts {
    fn default() -> Self {
        Self {
            leases: Default::default(),
            capacity: Arc::new(Semaphore::new(128)),
        }
    }
}

pub async fn connect(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
    Query(source): Query<SourceQuery>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Result<Response> {
    crate::ensure!(
        source
            .identity
            .as_deref()
            .is_none_or(firemage_wire::is_tree_identity),
        "invalid mount source identity"
    );
    crate::ensure!(
        headers.contains_key("authorization"),
        "remote mount connection requires a bearer token"
    );
    let row = firemage_queries::mount_owned(&app.runtime.db, &identity.user.id, &id).await?;
    let expected = source.revision.ok_or_else(|| {
        firemage_errors::invalid!(
            "mount source requires a catalog revision; upgrade the connecting Firemage client"
        )
    })?;
    firemage_errors::ensure_state!(
        expected > 0 && u64::try_from(row.revision).ok() == Some(expected),
        "mount definition changed; reload it and reconnect source"
    );
    let definition: firemage_wire::MountDefinition =
        serde_json::from_str(&row.spec).map_err(anyhow::Error::from)?;
    firemage_errors::ensure_state!(
        matches!(definition.source, firemage_wire::MountSource::Remote { .. }),
        "mount source is not a remote directory"
    );
    firemage_errors::ensure_permitted!(
        app.runtime.config.mount_policy().allow_remote,
        "remote mounts are disabled by host policy"
    );
    let revision = row.revision;
    let permit = app
        .remote_mounts
        .capacity
        .clone()
        .try_acquire_owned()
        .map_err(|_| firemage_errors::unavailable!("remote mount connection limit reached"))?;
    let epoch = {
        let _leases = app.remote_mounts.leases.lock().await;
        next_epoch(&app.runtime, &id)?
    };
    let tracked = app.updates.session();
    // The source's sync session runs in the upgrade's task, under the request's trace.
    let parent = opentelemetry::Context::current();
    let mut response = ws
        .protocols(["firemage-mount"])
        .max_frame_size(65536)
        .max_message_size(65536)
        .on_upgrade(move |socket| async move {
            let _tracked = tracked;
            let _permit = permit;
            let (user, mount) = (identity.user.id.clone(), id.clone());
            tracing::info!(%user, %mount, "remote mount connected");
            let unit = firemage_trace_context::Unit::new(firemage_trace_context::Operation::MountSync);
            let synced = unit.run_result(session(socket, &app, &identity, &id, epoch, revision, source));
            match opentelemetry::context::FutureExt::with_context(synced, parent).await {
                Ok(()) => tracing::info!(%user, %mount, "remote mount disconnected"),
                Err(error) => tracing::info!(%user, %mount, error = %format_args!("{error:#}"), "remote mount disconnected"),
            }
        });
    response.headers_mut().insert(
        "x-firemage-mount-epoch",
        epoch.to_string().parse().map_err(anyhow::Error::from)?,
    );
    Ok(response)
}

async fn session(
    mut socket: WebSocket,
    app: &App,
    identity: &Identity,
    id: &str,
    epoch: u64,
    revision: i64,
    source: SourceQuery,
) -> anyhow::Result<()> {
    let (local, remote) = std::os::unix::net::UnixStream::pair()?;
    local.set_nonblocking(true)?;
    let mut stream = tokio::net::UnixStream::from_std(local)?;
    let (cancel, mut cancelled) = oneshot::channel();
    {
        let mut leases = app.remote_mounts.leases.lock().await;
        anyhow::ensure!(
            leases.get(id).is_none_or(|(current, _)| *current < epoch),
            "mount source lease already replaced"
        );
        if let Some((_, previous)) = leases.insert(id.into(), (epoch, cancel)) {
            let _ = previous.send(());
        }
    }
    let runtime = app.runtime.clone();
    let owner = identity.user.id.clone();
    let mount_id = id.to_owned();
    // Authorization queries in the relay must not suspend a connection task holding the DB pool.
    let mut connecting = tokio_util::task::AbortOnDropHandle::new(tokio::spawn(async move {
        runtime
            .connect_mount_source(
                &owner,
                &mount_id,
                remote,
                epoch,
                source.identity,
                source.rebind,
                revision,
            )
            .await
    }));
    let mut connected = false;
    let result = async {
        let mut bytes = vec![0; 65536];
        let mut heartbeat = tokio::time::interval(Duration::from_secs(1));
        let mut keepalive = tokio::time::interval(Duration::from_secs(20));
        let mut last_frame = std::time::Instant::now();
        // Revocation is checked at most once a second, as the heartbeat does, not per 64 KiB frame.
        let mut verified: Option<std::time::Instant> = None;
        loop {
            tokio::select! {
                _ = app.updates.stopped() => break,
                result = &mut connecting, if !connected => { connected = true; result??; }
                _ = &mut cancelled => break,
                count = stream.read(&mut bytes) => {
                    let count = count?; if count == 0 { break; }
                    tokio::time::timeout(Duration::from_secs(10), socket.send(Message::Binary(bytes[..count].to_vec().into()))).await??;
                }
                message = socket.recv() => {
                    let Some(message) = message else { break; };
                    last_frame = std::time::Instant::now();
                    match message? {
                        Message::Binary(bytes) => {
                            if verified.is_none_or(|at| at.elapsed() >= Duration::from_secs(1)) {
                                ensure_current(app, identity, id, epoch, revision).await?;
                                verified = Some(std::time::Instant::now());
                            }
                            tokio::time::timeout(Duration::from_secs(10), stream.write_all(&bytes)).await??;
                        }
                        Message::Close(_) => break,
                        Message::Ping(_) | Message::Pong(_) => {},
                        Message::Text(_) => anyhow::bail!("mount channel requires binary frames"),
                    }
                }
                _ = heartbeat.tick() => {
                    ensure_current(app, identity, id, epoch, revision).await?;
                    verified = Some(std::time::Instant::now());
                    anyhow::ensure!(last_frame.elapsed() < Duration::from_secs(90), "remote mount client stopped responding");
                }
                _ = keepalive.tick() => {
                    tokio::time::timeout(Duration::from_secs(5), socket.send(Message::Ping(Vec::new().into()))).await??;
                }
            }
        }
        anyhow::Ok(())
    }.await;
    drop(stream);
    if !connected {
        let _ = connecting.await;
    }
    let cleanup = app
        .runtime
        .disconnect_mount_source(&identity.user.id, id, epoch)
        .await;
    let mut leases = app.remote_mounts.leases.lock().await;
    if leases.get(id).is_some_and(|(current, _)| *current == epoch) {
        leases.remove(id);
    }
    result.and(cleanup)
}
