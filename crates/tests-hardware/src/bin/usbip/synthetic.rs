use anyhow::{Result, ensure};
use firemage_hardware_worker::{RawUsbObserver, RawUsbWorkerConfig};
use firemage_usbip_protocol::LayoutObservation;
use serde::{Deserialize, de::DeserializeOwned};
use std::{
    future::Future,
    os::fd::{FromRawFd, OwnedFd},
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UnixStream,
    sync::Mutex,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Initial {
    devid: u32,
    descriptors: Vec<u8>,
    observed: LayoutObservation,
}

struct Observer {
    connection: Mutex<UnixStream>,
    confirmations: Arc<AtomicU64>,
}

impl Observer {
    async fn request<T: DeserializeOwned>(&self, operation: &[u8]) -> Result<T> {
        let mut connection = self.connection.lock().await;
        connection.write_all(operation).await?;
        let mut response = Vec::new();
        loop {
            ensure!(response.len() < 4096, "synthetic observation exceeds limit");
            let byte = connection.read_u8().await?;
            if byte == b'\n' {
                return Ok(serde_json::from_slice(&response)?);
            }
            response.push(byte);
        }
    }
}

impl RawUsbObserver for Observer {
    fn observe(&self) -> Pin<Box<dyn Future<Output = Result<LayoutObservation>> + Send + '_>> {
        Box::pin(async move {
            let observed = self.request(b"{\"op\":\"observe\"}\n").await?;
            self.confirmations.fetch_add(1, Ordering::Relaxed);
            Ok(observed)
        })
    }
}

// Only the test executable accepts an emulated peripheral; production lease authorization is unchanged.
pub(super) fn run(args: &[String]) -> Result<()> {
    ensure!(
        args.len() == 7,
        "usage: firemage-test-usbip --synthetic KERNEL_FD GUEST_FD OBSERVER_FD UID GID"
    );
    let descriptors = args[2..5]
        .iter()
        .map(|value| value.parse::<i32>())
        .collect::<Result<Vec<_>, _>>()?;
    ensure!(
        descriptors.iter().all(|value| *value >= 3)
            && descriptors[0] != descriptors[1]
            && descriptors[0] != descriptors[2]
            && descriptors[1] != descriptors[2],
        "invalid synthetic descriptors"
    );
    let mut descriptors = descriptors
        .into_iter()
        .map(|fd| unsafe { OwnedFd::from_raw_fd(fd) });
    let kernel = descriptors.next().unwrap();
    let guest = descriptors.next().unwrap();
    let control = std::os::unix::net::UnixStream::from(descriptors.next().unwrap());
    control.set_nonblocking(true)?;
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let confirmations = Arc::new(AtomicU64::new(0));
            let observer = Arc::new(Observer {
                connection: Mutex::new(UnixStream::from_std(control)?),
                confirmations: confirmations.clone(),
            });
            let initial: Initial = tokio::time::timeout(
                std::time::Duration::from_secs(3),
                observer.request(b"{\"op\":\"initial\"}\n"),
            )
            .await??;
            super::supervise(
                RawUsbWorkerConfig {
                    uid: args[5].parse()?,
                    gid: args[6].parse()?,
                    generation: 1,
                    cgroup_procs: None,
                    devid: initial.devid,
                    descriptors: initial.descriptors,
                    observed: initial.observed,
                },
                kernel,
                guest,
                observer,
                confirmations,
            )
            .await
        })
}
