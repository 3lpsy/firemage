use std::{
    future::Future,
    task::{Context, Waker},
    time::Duration,
};

use anyhow::Result;
use firemage_hardware_worker::spawn_raw_usb;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;

use super::support::*;

pub async fn revoke_observation() -> Result<()> {
    let observer = observer(1);
    let (worker, mut host, mut guest) = fixture(observer.clone()).await?;
    guest.write_all(&set_interface(1)).await?;
    host.read_exact(&mut [0; 48]).await?;
    host.write_all(&completion(1, &[])).await?;
    observer.started.notified().await;
    tokio::time::timeout(Duration::from_secs(1), worker.shutdown()).await?;
    assert_eq!(host.read(&mut [0; 1]).await?, 0);
    assert_eq!(guest.read(&mut [0; 1]).await?, 0);
    Ok(())
}

pub async fn abandon_initialization() -> Result<()> {
    let (kernel, host) = pair()?;
    let (remote, guest) = pair()?;
    // Launch writes the worker PID to `cgroup_procs`; a pipe there identifies this trial's child.
    let (mut reported, procs) = std::io::pipe()?;
    let mut config = config();
    config.cgroup_procs = Some(std::sync::Arc::new(std::fs::File::from(
        std::os::fd::OwnedFd::from(procs),
    )));
    let mut spawn = Box::pin(spawn_raw_usb(
        config,
        kernel,
        remote,
        observer(1),
        CancellationToken::new(),
    ));
    assert!(
        spawn
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
            .is_pending()
    );
    let mut pid = [0; 20];
    let length = std::io::Read::read(&mut reported, &mut pid)?;
    let pid: u32 = std::str::from_utf8(&pid[..length])?.parse()?;
    drop(spawn);
    // Drop must kill and reap the worker: its PID is gone or no longer names our child.
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
    let parent = stat
        .rsplit_once(") ")
        .and_then(|(_, fields)| fields.split_whitespace().nth(1));
    assert_ne!(parent, Some(std::process::id().to_string().as_str()));
    // No runtime polling is available to clean up the partially initialized child or transferred FDs.
    for peer in [host, guest] {
        let mut peer = peer.into_std()?;
        peer.set_nonblocking(false)?;
        peer.set_read_timeout(Some(Duration::from_secs(2)))?;
        assert_eq!(std::io::Read::read(&mut peer, &mut [0; 1])?, 0);
    }
    Ok(())
}

pub async fn invalid_stream() -> Result<()> {
    let (kernel, mut host) = pair()?;
    let (datagram, _peer) = std::os::unix::net::UnixDatagram::pair()?;
    assert!(
        spawn_raw_usb(
            config(),
            kernel,
            datagram.into(),
            observer(1),
            CancellationToken::new()
        )
        .await
        .is_err()
    );
    assert_eq!(host.read(&mut [0; 1]).await?, 0);
    Ok(())
}
