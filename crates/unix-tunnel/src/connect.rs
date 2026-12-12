#![allow(unsafe_code)]
use crate::{
    ResolvedGrant, channel, discovery,
    helper::{Failure, Request, ensure_peer},
    launch,
};
use anyhow::{Result, ensure};
use std::{
    os::{
        fd::AsRawFd,
        unix::net::{UnixDatagram, UnixStream},
    },
    sync::LazyLock,
    time::Duration,
};
use tokio::{io::unix::AsyncFd, sync::Semaphore};
use tokio_util::sync::CancellationToken;

pub(crate) static CONNECTORS: LazyLock<Semaphore> = LazyLock::new(|| Semaphore::new(32));

/// The tracked caller must await this operation after cancellation so helper cleanup finishes.
pub async fn connect(
    grant: &ResolvedGrant,
    cancel: &CancellationToken,
) -> Result<tokio::net::UnixStream> {
    connect_endpoint(&grant.endpoint(), cancel).await
}

/// Host-only service setup. The caller must enforce its own device or named-grant authority.
/// Errors stay generic; `last_failure` keeps the detail for administrators.
pub async fn connect_endpoint(
    endpoint: &crate::HostEndpoint,
    cancel: &CancellationToken,
) -> Result<tokio::net::UnixStream> {
    endpoint.ensure_valid()?;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let _permit = tokio::select! {
        biased;
        _ = cancel.cancelled() => anyhow::bail!("Unix socket connection cancelled"),
        _ = tokio::time::sleep_until(deadline) => anyhow::bail!("Unix socket connection timed out"),
        permit = CONNECTORS.acquire() => permit?,
    };
    let attempt = match discovery::prepare(endpoint) {
        Ok(attempt) => attempt,
        Err(error) => {
            discovery::record(endpoint, None, None, &error);
            let is_missing = error
                .downcast_ref::<std::io::Error>()
                .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound);
            anyhow::bail!(if is_missing {
                "Unix socket unavailable"
            } else {
                "Unix socket identity changed"
            });
        }
    };
    let expected = attempt.peer.uid;
    let (parent, child_socket) = UnixDatagram::pair()?;
    let mut child = launch::launch(endpoint, &child_socket)
        .map_err(|_| anyhow::anyhow!("Unix socket access denied"))?;
    drop(child_socket);
    parent.set_nonblocking(true)?;
    let channel = AsyncFd::new(parent)?;
    let data = serde_json::to_vec(&Request {
        path: endpoint.path.clone(),
        peer_uid: expected,
        uid: endpoint.uid,
        gid: endpoint.gid,
        empty_groups: unsafe { libc::geteuid() } == 0,
    })?;
    let operation = async {
        channel::send(channel.get_ref(), &data, None)?;
        let (reply, fds) = loop {
            let mut ready = channel.readable().await?;
            match ready.try_io(|fd| channel::receive(fd.get_ref())) {
                Ok(result) => break result?,
                Err(_) => continue,
            }
        };
        if reply != b"ok" {
            ensure!(fds.is_empty(), "invalid Unix connector descriptor");
            let failure: Failure = serde_json::from_slice(&reply)
                .map_err(|_| anyhow::anyhow!("Unix socket unavailable"))?;
            return Err(failure.into());
        }
        let [fd]: [std::os::fd::OwnedFd; 1] = fds
            .try_into()
            .map_err(|_| anyhow::anyhow!("invalid Unix connector descriptor"))?;
        let stream = UnixStream::from(fd);
        ensure_stream(&stream)?;
        ensure_peer(&stream, expected)?;
        loop {
            if let Some(status) = child.0.try_wait()? {
                ensure!(status.success(), "Unix socket unavailable");
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        stream.set_nonblocking(true)?;
        Ok(tokio::net::UnixStream::from_std(stream)?)
    };
    let result = tokio::select! {
        biased;
        _ = cancel.cancelled() => Err(anyhow::anyhow!("Unix socket connection cancelled")),
        _ = tokio::time::sleep_until(deadline) => Err(anyhow::anyhow!("Unix socket connection timed out")),
        result = operation => result,
    };
    // Reap before the global permit or tracked task is released; Drop is a defensive fallback.
    child.reap()?;
    match result {
        Ok(stream) => {
            attempt.succeeded(endpoint)?;
            Ok(stream)
        }
        Err(error) => {
            if discovery::is_recorded(&error) {
                let listener = error.downcast_ref::<Failure>().and_then(|f| f.listener);
                discovery::record(endpoint, Some(expected), listener, &error);
            }
            Err(anyhow::anyhow!(
                "{}",
                error
                    .to_string()
                    .lines()
                    .next()
                    .unwrap_or("Unix socket unavailable")
            ))
        }
    }
}

pub(crate) fn ensure_stream(stream: &UnixStream) -> Result<()> {
    for (option, expected) in [
        (libc::SO_DOMAIN, libc::AF_UNIX),
        (libc::SO_TYPE, libc::SOCK_STREAM),
        (libc::SO_ACCEPTCONN, 0),
    ] {
        let mut value = 0i32;
        let mut len = size_of_val(&value) as libc::socklen_t;
        let rc = unsafe {
            libc::getsockopt(
                stream.as_raw_fd(),
                libc::SOL_SOCKET,
                option,
                (&mut value as *mut i32).cast(),
                &mut len,
            )
        };
        ensure!(
            rc == 0 && len as usize == size_of_val(&value) && value == expected,
            "invalid Unix connector descriptor"
        );
    }
    stream
        .peer_addr()
        .map_err(|_| anyhow::anyhow!("invalid Unix connector descriptor"))?;
    Ok(())
}
