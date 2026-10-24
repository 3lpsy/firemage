use anyhow::Result;
use firemage_usbip_protocol::DescriptorLayout;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::{support::*, wait_closed};

pub async fn short_transfer(revoke: bool) -> Result<()> {
    use std::io::{Read, Write};
    let (worker, host, guest) = fixture(observer(1)).await?;
    let mut host = host.into_std()?;
    let mut guest = guest.into_std()?;
    for socket in [&host, &guest] {
        socket.set_nonblocking(false)?;
        socket.set_read_timeout(Some(std::time::Duration::from_secs(2)))?;
        socket.set_write_timeout(Some(std::time::Duration::from_secs(2)))?;
    }
    // No parent runtime polling can collect progress or a terminal message during this exchange and kill.
    guest.write_all(&submit(1, 4))?;
    host.read_exact(&mut [0; 48])?;
    host.write_all(&completion(1, b"ping"))?;
    let mut reply = [0; 52];
    guest.read_exact(&mut reply)?;
    assert_eq!(&reply[48..], b"ping");
    if revoke {
        worker.revoke();
        assert_eq!(host.read(&mut [0; 1])?, 0);
    } else {
        drop(host);
    }
    assert_eq!(guest.read(&mut [0; 1])?, 0);
    let counters = worker.status().counters;
    assert_eq!(counters.submitted_transfers, 1);
    assert_eq!(counters.completed_transfers, 1);
    assert_eq!(counters.bytes_to_host, 48);
    // A SIGKILL can land between the final write syscall and byte accounting, but not before completion accounting.
    assert!(counters.bytes_to_guest <= 52);
    worker.shutdown().await;
    assert_eq!(worker.status().counters, counters);
    Ok(())
}

pub async fn transfer_accounting() -> Result<()> {
    let (worker, mut host, mut guest) = fixture(observer(1)).await?;
    let requests = [submit(1, 0), unlink(2, 1)].concat();
    guest.write_all(&requests).await?;
    let mut forwarded = [0; 96];
    host.read_exact(&mut forwarded).await?;
    assert_eq!(forwarded.as_slice(), requests);
    let mut reply = completion(2, &[]);
    put(&mut reply, 0, 4);
    host.write_all(&reply).await?;
    let mut response = [0; 48];
    guest.read_exact(&mut response).await?;
    assert_eq!(response.as_slice(), reply);
    // A late completion retires its tombstone, but must not count as another completed transfer.
    host.write_all(&completion(1, &[])).await?;
    guest.write_all(&submit(3, 0)).await?;
    host.read_exact(&mut response).await?;
    let mut failed = completion(3, &[]);
    put(&mut failed, 20, (-32i32) as u32);
    host.write_all(&failed).await?;
    guest.read_exact(&mut response).await?;
    assert_eq!(response.as_slice(), failed);
    drop(guest);
    assert_eq!(host.read(&mut [0; 1]).await?, 0);
    wait_closed(&worker).await;
    let counters = worker.status().counters;
    assert_eq!(counters.guest_frames, 3);
    assert_eq!(counters.host_frames, 3);
    assert_eq!(counters.submitted_transfers, 2);
    assert_eq!(counters.completed_transfers, 1);
    assert_eq!(counters.transfer_errors, 1);
    assert_eq!(counters.errors, 0);
    Ok(())
}

pub async fn iso_error_accounting() -> Result<()> {
    let mut config = config();
    config.descriptors[39] = 1;
    config.observed = DescriptorLayout::parse(&config.descriptors)?.expected_layout(1, &[])?;
    let (worker, mut host, mut guest) = fixture_with_config(config, observer(1)).await?;
    let mut request = submit(1, 8);
    put(&mut request, 32, 2);
    for words in [[0, 4, 0, 0], [4, 4, 0, 0]] {
        request.extend(words.into_iter().flat_map(u32::to_be_bytes));
    }
    guest.write_all(&request).await?;
    let mut forwarded = vec![0; request.len()];
    host.read_exact(&mut forwarded).await?;
    assert_eq!(forwarded, request);
    let mut response = completion(1, b"ping");
    put(&mut response, 32, 2);
    put(&mut response, 36, 1);
    for words in [[0, 4, 4, 0], [4, 4, 0, (-18i32) as u32]] {
        response.extend(words.into_iter().flat_map(u32::to_be_bytes));
    }
    host.write_all(&response).await?;
    forwarded.resize(response.len(), 0);
    guest.read_exact(&mut forwarded).await?;
    assert_eq!(forwarded, response);
    drop(guest);
    assert_eq!(host.read(&mut [0; 1]).await?, 0);
    wait_closed(&worker).await;
    let counters = worker.status().counters;
    assert_eq!(counters.submitted_transfers, 1);
    assert_eq!(counters.completed_transfers, 1);
    assert_eq!(counters.transfer_errors, 1);
    assert_eq!(counters.errors, 0);
    Ok(())
}
