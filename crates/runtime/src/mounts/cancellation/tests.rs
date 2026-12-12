use super::{Lease, acknowledged};
use crate::Runtime;
use std::{io::Read, os::unix::net::UnixStream, sync::Arc, time::Duration};

#[tokio::test]
async fn canceled_admission_cannot_publish_a_stream_and_fencing_closes_late_descriptor_clones() {
    let runtime = Runtime::new(
        firemage_queries::connect("sqlite::memory:").await.unwrap(),
        Default::default(),
    );
    let cancelled = tokio_util::sync::CancellationToken::new();
    let (stream, mut peer) = UnixStream::pair().unwrap();
    cancelled.cancel();
    assert!(
        runtime
            .track_cancelled_mount_stream("vm", "canceled", &stream, &cancelled)
            .is_err()
    );
    assert!(runtime.mount_leases.lock().unwrap().is_empty());
    let live = tokio_util::sync::CancellationToken::new();
    runtime
        .track_cancelled_mount_stream("vm", "live", &stream, &live)
        .unwrap();
    live.cancel();
    runtime
        .fence_mount_transfers("vm", Some("live"))
        .await
        .unwrap();
    use std::io::Write;
    assert!(
        stream
            .try_clone()
            .unwrap()
            .write_all(b"late writer")
            .is_err()
    );
    assert_eq!(peer.read(&mut [0]).unwrap(), 0);
}

#[tokio::test]
async fn grace_preserves_late_success_and_leaves_stalled_or_failed_workers_unsettled() {
    let mut tasks = tokio::task::JoinSet::new();
    tasks.spawn(async {
        tokio::time::sleep(Duration::from_millis(150)).await;
        ("settled".into(), Ok(()))
    });
    tasks.spawn(async { ("failed".into(), Err(anyhow::anyhow!("no acknowledgement"))) });
    tasks.spawn(async {
        tokio::time::sleep(Duration::from_secs(30)).await;
        ("blocked".into(), Ok(()))
    });
    assert_eq!(
        acknowledged(&mut tasks, Duration::from_millis(300)).await,
        ["settled"]
    );
    assert_eq!(tasks.len(), 1);
}

#[tokio::test]
async fn terminating_shared_worker_invalidates_every_vm_without_closing_other_mounts() {
    let runtime = Runtime::new(
        firemage_queries::connect("sqlite::memory:").await.unwrap(),
        Default::default(),
    );
    let mut peers = Vec::new();
    for (vm, mount) in [
        ("first", "shared"),
        ("second", "shared"),
        ("first", "other"),
    ] {
        let (stream, peer) = UnixStream::pair().unwrap();
        runtime.mount_leases.lock().unwrap().insert(
            (vm.into(), mount.into()),
            Lease {
                stream: Arc::new(stream),
            },
        );
        runtime
            .mount_streams
            .lock()
            .await
            .entry(vm.into())
            .or_default()
            .push(mount.into());
        peer.set_nonblocking(true).unwrap();
        peers.push(peer);
    }
    runtime.disconnect_mount_worker_streams("shared").await;
    assert_eq!(peers[0].read(&mut [0]).unwrap(), 0);
    assert_eq!(peers[1].read(&mut [0]).unwrap(), 0);
    assert_eq!(
        peers[2].read(&mut [0]).unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    assert_eq!(runtime.mount_leases.lock().unwrap().len(), 1);
    let streams = runtime.mount_streams.lock().await;
    assert_eq!(streams["first"], ["other"]);
    assert!(streams["second"].is_empty());
}
