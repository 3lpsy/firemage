use std::time::Duration;

use anyhow::Result;
use firemage_hardware_worker::{RawUsbPhase, RawUsbWorker};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[path = "raw_support.rs"]
mod support;
use support::*;

#[path = "raw_lifecycle.rs"]
mod lifecycle;

#[path = "raw_metrics.rs"]
mod metrics;

async fn wait_closed(worker: &RawUsbWorker) {
    tokio::time::timeout(Duration::from_secs(2), async {
        while worker.is_running() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
}

async fn exchange() -> Result<()> {
    let (worker, mut host, mut guest) = fixture(observer(1)).await?;
    let request = submit(1, 4);
    guest.write_all(&request[..7]).await?;
    tokio::time::sleep(Duration::from_millis(10)).await;
    guest.write_all(&request[7..]).await?;
    let mut forwarded = vec![0; request.len()];
    host.read_exact(&mut forwarded).await?;
    assert_eq!(forwarded, request);
    let reply = completion(1, b"ping");
    host.write_all(&reply[..13]).await?;
    tokio::time::sleep(Duration::from_millis(10)).await;
    host.write_all(&reply[13..]).await?;
    forwarded.resize(reply.len(), 0);
    guest.read_exact(&mut forwarded).await?;
    assert_eq!(forwarded, reply);
    let next = submit(3, 0);
    guest
        .write_all(&[unlink(2, 1), next.clone()].concat())
        .await?;
    let mut synthetic = [0; 48];
    guest.read_exact(&mut synthetic).await?;
    assert_eq!(u32::from_be_bytes(synthetic[0..4].try_into()?), 4);
    forwarded.resize(48, 0);
    host.read_exact(&mut forwarded).await?;
    assert_eq!(forwarded, next);
    drop(guest);
    assert_eq!(host.read(&mut [0; 1]).await?, 0);
    wait_closed(&worker).await;
    let status = worker.status();
    assert_eq!(status.phase, RawUsbPhase::Closed);
    assert_eq!(status.counters.guest_frames, 3);
    assert_eq!(status.counters.submitted_transfers, 2);
    assert_eq!(status.counters.completed_transfers, 1);
    assert_eq!(status.counters.transfer_errors, 0);
    assert_eq!(status.counters.bytes_to_host, 96);
    assert_eq!(status.counters.bytes_to_guest, 100);
    Ok(())
}

async fn change(mismatch: bool, timeout: bool) -> Result<()> {
    let observer = observer(if mismatch { 0 } else { 1 });
    let (worker, mut host, mut guest) = fixture(observer.clone()).await?;
    let request = set_interface(1);
    guest.write_all(&request).await?;
    let mut bytes = vec![0; 48];
    host.read_exact(&mut bytes).await?;
    assert_eq!(bytes, request);
    let reply = completion(1, &[]);
    host.write_all(&reply).await?;
    observer.started.notified().await;
    assert!(
        tokio::time::timeout(Duration::from_millis(50), guest.read(&mut bytes))
            .await
            .is_err()
    );
    if !timeout {
        observer.release.add_permits(1);
    }
    if mismatch || timeout {
        assert_eq!(guest.read(&mut bytes).await?, 0);
        assert_eq!(host.read(&mut bytes).await?, 0);
        wait_closed(&worker).await;
        assert_eq!(worker.status().phase, RawUsbPhase::Failed);
        assert_eq!(worker.status().counters.submitted_transfers, 1);
        assert_eq!(worker.status().counters.completed_transfers, 0);
    } else {
        guest.read_exact(&mut bytes).await?;
        assert_eq!(bytes, reply);
        let next = submit(2, 8);
        guest.write_all(&next).await?;
        host.read_exact(&mut bytes).await?;
        assert_eq!(bytes, next);
        worker.shutdown().await;
        assert_eq!(guest.read(&mut bytes).await?, 0);
        assert_eq!(host.read(&mut bytes).await?, 0);
    }
    Ok(())
}

async fn invalid() -> Result<()> {
    let (worker, mut host, mut guest) = fixture(observer(1)).await?;
    let mut wrong = submit(1, 4);
    put(&mut wrong, 8, DEVICE + 1);
    guest.write_all(&wrong).await?;
    assert_eq!(host.read(&mut [0; 1]).await?, 0);
    assert_eq!(guest.read(&mut [0; 1]).await?, 0);
    wait_closed(&worker).await;
    let status = worker.status();
    assert_eq!(status.phase, RawUsbPhase::Failed);
    assert_eq!(status.counters.errors, 1);
    assert_eq!(status.counters.submitted_transfers, 0);
    assert_eq!(status.counters.completed_transfers, 0);
    assert!(status.reason.unwrap().len() <= 256);
    Ok(())
}

async fn drop_without_polling(revoke: bool) -> Result<()> {
    use std::io::Read;
    let (worker, host, guest) = fixture(observer(1)).await?;
    let stopped = worker.stopped();
    let mut host = host.into_std()?;
    let mut guest = guest.into_std()?;
    for socket in [&host, &guest] {
        socket.set_nonblocking(false)?;
        socket.set_read_timeout(Some(Duration::from_secs(2)))?;
    }
    if revoke {
        worker.revoke();
        assert!(!worker.is_running());
    } else {
        drop(worker);
    }
    // A current-thread runtime cannot run the supervisor while these blocking reads prove both FDs closed.
    assert_eq!(host.read(&mut [0; 1])?, 0);
    assert_eq!(guest.read(&mut [0; 1])?, 0);
    tokio::time::timeout(Duration::from_secs(1), stopped).await?;
    Ok(())
}

pub fn trials() -> Vec<libtest_mimic::Trial> {
    [
        "fragmented_and_coalesced_frames",
        "transfer_accounting",
        "short_transfer_revoke",
        "short_transfer_peer_eof",
        "iso_error_accounting",
        "layout_confirmation",
        "layout_mismatch",
        "observer_timeout",
        "invalid_header",
        "drop_without_polling",
        "revoke_without_polling",
        "revoke_during_observation",
        "abandon_initialization",
        "invalid_initial_stream",
    ]
    .into_iter()
    .map(|case| {
        libtest_mimic::Trial::test(format!("raw_usb_{case}"), move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(async {
                    tokio::time::timeout(Duration::from_secs(15), async {
                        match case {
                            "fragmented_and_coalesced_frames" => exchange().await,
                            "transfer_accounting" => metrics::transfer_accounting().await,
                            "short_transfer_revoke" => metrics::short_transfer(true).await,
                            "short_transfer_peer_eof" => metrics::short_transfer(false).await,
                            "iso_error_accounting" => metrics::iso_error_accounting().await,
                            "layout_confirmation" => change(false, false).await,
                            "layout_mismatch" => change(true, false).await,
                            "observer_timeout" => change(false, true).await,
                            "invalid_header" => invalid().await,
                            "drop_without_polling" => drop_without_polling(false).await,
                            "revoke_without_polling" => drop_without_polling(true).await,
                            "revoke_during_observation" => lifecycle::revoke_observation().await,
                            "abandon_initialization" => lifecycle::abandon_initialization().await,
                            "invalid_initial_stream" => lifecycle::invalid_stream().await,
                            _ => unreachable!(),
                        }
                    })
                    .await?
                })
                .map_err(|error: anyhow::Error| error.to_string().into())
        })
        .with_ignored_flag(true)
    })
    .collect()
}
