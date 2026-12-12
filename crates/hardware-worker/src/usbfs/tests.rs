use super::{
    model::UsbfsObserver,
    observation,
    process::{Process, ProcessGuard},
};
use anyhow::Result;
use firemage_usbfs_adapter::{Initial, UsbfsLayout};
use firemage_usbip_protocol::DescriptorLayout;
use std::{future::Future, pin::Pin, process::Command, sync::Arc, time::Duration};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio_util::sync::CancellationToken;

fn initial() -> Initial {
    let descriptors = vec![
        18, 1, 0, 2, 0, 0, 0, 64, 0x34, 0x12, 0x78, 0x56, 0, 1, 0, 0, 0, 1, 9, 2, 18, 0, 1, 1, 0,
        0x80, 50, 9, 4, 0, 0, 0, 0xff, 0, 0, 0,
    ];
    Initial {
        devid: 0x10001,
        observed: DescriptorLayout::parse(&descriptors)
            .unwrap()
            .expected_layout(0, &[])
            .unwrap(),
        descriptors,
    }
}

struct Blocked(tokio::sync::Notify);
impl UsbfsObserver for Blocked {
    fn observe(&self) -> Pin<Box<dyn Future<Output = Result<UsbfsLayout>> + Send + '_>> {
        Box::pin(async move {
            self.0.notify_one();
            std::future::pending().await
        })
    }
}

#[tokio::test]
async fn deadline_keeps_process_owned_until_pidfd_revocation_reaps_it() {
    let child = Command::new("/bin/sleep").arg("30").spawn().unwrap();
    let process = ProcessGuard(
        Process::new(firemage_worker_sandbox::WorkerProcess { child, relay: None }).unwrap(),
    );
    assert!(process.0.wait(Duration::from_millis(10)).await.is_err());
    let observed = process.0.clone();
    drop(process);
    let status = observed.wait(Duration::from_secs(2)).await.unwrap();
    assert!(!status.success());
    // Waiting twice observes the same owned exit without another waitpid or a numeric-PID signal.
    assert_eq!(
        observed.wait(Duration::from_millis(10)).await.unwrap(),
        status
    );
}

#[tokio::test]
async fn cancellation_drops_a_blocked_observation_and_its_socket() {
    let (parent, client) = tokio::net::UnixStream::pair().unwrap();
    let observer = Arc::new(Blocked(tokio::sync::Notify::new()));
    let cancel = CancellationToken::new();
    let stopped = cancel.clone();
    let callback = observer.clone();
    let task = tokio::spawn(async move {
        tokio::select! {
            _ = stopped.cancelled() => Ok(()),
            result = observation::serve(parent, initial(), callback) => result,
        }
    });
    let mut client = BufReader::new(client);
    client
        .get_mut()
        .write_all(b"{\"op\":\"initial\"}\n")
        .await
        .unwrap();
    let mut line = String::new();
    client.read_line(&mut line).await.unwrap();
    let received: Initial = serde_json::from_str(&line).unwrap();
    assert_eq!(received.descriptors, initial().descriptors);
    client
        .get_mut()
        .write_all(b"{\"op\":\"usbfs_layout\"}\n")
        .await
        .unwrap();
    observer.0.notified().await;
    cancel.cancel();
    task.await.unwrap().unwrap();
    assert_eq!(client.read_line(&mut String::new()).await.unwrap(), 0);
}

#[tokio::test]
async fn observer_rejects_selectors_repeated_initialization_and_unbounded_requests() {
    for request in [
        b"{\"op\":\"initial\",\"bus_id\":\"1-2\"}\n".as_slice(),
        b"{\"op\":\"initial\"}\n",
        &[b'x'; 64],
    ] {
        let (parent, client) = tokio::net::UnixStream::pair().unwrap();
        let callback = Arc::new(Blocked(tokio::sync::Notify::new()));
        let task = tokio::spawn(observation::serve(parent, initial(), callback));
        let mut client = BufReader::new(client);
        client
            .get_mut()
            .write_all(b"{\"op\":\"initial\"}\n")
            .await
            .unwrap();
        client.read_line(&mut String::new()).await.unwrap();
        client.get_mut().write_all(request).await.unwrap();
        assert!(task.await.unwrap().is_err());
        assert_eq!(client.read_line(&mut String::new()).await.unwrap(), 0);
    }
}

#[tokio::test]
async fn rejected_device_consumes_descriptors_without_launching_a_child() {
    let (wire, mut peer) = std::os::unix::net::UnixStream::pair().unwrap();
    let result = super::parent::spawn_usbfs(
        super::model::UsbfsWorkerConfig {
            uid: 65534,
            gid: 65534,
            generation: 1,
            initial: initial(),
            cgroup_procs: None,
        },
        std::fs::File::open("/dev/null").unwrap().into(),
        wire.into(),
        Arc::new(Blocked(tokio::sync::Notify::new())),
        CancellationToken::new(),
    )
    .await;
    assert!(result.is_err());
    peer.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
    assert_eq!(std::io::Read::read(&mut peer, &mut [0u8; 1]).unwrap(), 0);
}
