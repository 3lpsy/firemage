use std::{future::Future, os::fd::OwnedFd, pin::Pin, sync::Arc};

use anyhow::Result;
use firemage_hardware_worker::{RawUsbObserver, RawUsbWorker, RawUsbWorkerConfig, spawn_raw_usb};
use firemage_usbip_protocol::{DescriptorLayout, LayoutObservation};
use tokio::sync::{Notify, Semaphore};
use tokio_util::sync::CancellationToken;

pub const DEVICE: u32 = 0x10002;

pub struct Observer {
    pub started: Notify,
    pub release: Semaphore,
    pub layout: LayoutObservation,
}
impl RawUsbObserver for Observer {
    fn observe(&self) -> Pin<Box<dyn Future<Output = Result<LayoutObservation>> + Send + '_>> {
        Box::pin(async move {
            self.started.notify_one();
            let _permit = self.release.acquire().await?;
            Ok(self.layout.clone())
        })
    }
}

pub fn descriptors() -> Vec<u8> {
    vec![
        18, 1, 0, 2, 0, 0, 0, 64, 0x34, 0x12, 0x78, 0x56, 0, 1, 0, 0, 0, 1, 9, 2, 41, 0, 1, 1, 0,
        0x80, 50, 9, 4, 0, 0, 1, 0xff, 0, 0, 0, 7, 5, 0x81, 2, 64, 0, 1, 9, 4, 0, 1, 1, 0xff, 0, 0,
        0, 7, 5, 0x81, 3, 64, 0, 1,
    ]
}

pub fn observer(alternate: u8) -> Arc<Observer> {
    Arc::new(Observer {
        started: Notify::new(),
        release: Semaphore::new(0),
        layout: DescriptorLayout::parse(&descriptors())
            .unwrap()
            .expected_layout(1, &[(0, alternate)])
            .unwrap(),
    })
}

pub fn pair() -> Result<(OwnedFd, tokio::net::UnixStream)> {
    let (worker, client) = std::os::unix::net::UnixStream::pair()?;
    client.set_nonblocking(true)?;
    Ok((worker.into(), tokio::net::UnixStream::from_std(client)?))
}

pub async fn fixture(
    observer: Arc<Observer>,
) -> Result<(RawUsbWorker, tokio::net::UnixStream, tokio::net::UnixStream)> {
    fixture_with_config(config(), observer).await
}

pub async fn fixture_with_config(
    config: RawUsbWorkerConfig,
    observer: Arc<Observer>,
) -> Result<(RawUsbWorker, tokio::net::UnixStream, tokio::net::UnixStream)> {
    let (kernel, host) = pair()?;
    let (remote, guest) = pair()?;
    let worker = spawn_raw_usb(config, kernel, remote, observer, CancellationToken::new()).await?;
    Ok((worker, host, guest))
}

pub fn config() -> RawUsbWorkerConfig {
    let (uid, gid) = super::super::identity();
    RawUsbWorkerConfig {
        uid,
        gid,
        generation: 1,
        cgroup_procs: None,
        devid: DEVICE,
        descriptors: descriptors(),
        observed: DescriptorLayout::parse(&descriptors())
            .unwrap()
            .expected_layout(1, &[])
            .unwrap(),
    }
}

pub fn put(frame: &mut [u8], offset: usize, value: u32) {
    frame[offset..offset + 4].copy_from_slice(&value.to_be_bytes());
}

pub fn submit(sequence: u32, length: usize) -> Vec<u8> {
    let mut frame = vec![0; 48];
    for (offset, value) in [
        (0, 1),
        (4, sequence),
        (8, DEVICE),
        (12, 1),
        (16, 1),
        (24, length as u32),
    ] {
        put(&mut frame, offset, value);
    }
    frame
}

pub fn completion(sequence: u32, payload: &[u8]) -> Vec<u8> {
    let mut frame = vec![0; 48];
    for (offset, value) in [(0, 3), (4, sequence), (24, payload.len() as u32)] {
        put(&mut frame, offset, value);
    }
    frame.extend_from_slice(payload);
    frame
}

pub fn unlink(sequence: u32, target: u32) -> Vec<u8> {
    let mut frame = vec![0; 48];
    for (offset, value) in [(0, 2), (4, sequence), (8, DEVICE), (20, target)] {
        put(&mut frame, offset, value);
    }
    frame
}

pub fn set_interface(sequence: u32) -> Vec<u8> {
    let mut frame = submit(sequence, 0);
    put(&mut frame, 12, 0);
    put(&mut frame, 16, 0);
    frame[40..48].copy_from_slice(&[1, 11, 1, 0, 0, 0, 0, 0]);
    frame
}
