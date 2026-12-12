#![allow(unsafe_code)]
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Default)]
struct PendingBroker {
    started: tokio::sync::Notify,
    released: AtomicUsize,
}
#[async_trait::async_trait]
impl Broker for PendingBroker {
    async fn connect(&self, _: &str, _: u64, _: u64) -> io::Result<std::net::TcpStream> {
        self.started.notify_one();
        std::future::pending().await
    }
    fn release(&self, _: u64) {
        self.released.fetch_add(1, Ordering::SeqCst);
    }
    fn observe(&self, _: ServiceObservation) {}
}

#[tokio::test]
async fn shutdown_reaps_child_while_rejection_is_backpressured() {
    let (parent, peer) = UnixDatagram::pair().unwrap();
    parent.set_nonblocking(true).unwrap();
    let frame = serde_json::to_vec(&ParentMessage::Rejected { request_id: 0 }).unwrap();
    loop {
        match parent.send(&frame) {
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
            Err(error) => panic!("{error}"),
        }
    }
    let channel = Arc::new(Channel::new(parent).unwrap());
    let peer = Channel::new(peer).unwrap();
    let mut definition: firemage_svcmap::ServiceMapDefinition = serde_json::from_value(serde_json::json!({
        "alias":"blocked-worker", "listener":{"mode":"tcp","bind":{"address":"127.0.0.1","port":18080}},
        "routes":[{"name":"route","guest_port":8080}]
    })).unwrap();
    definition.normalize().unwrap();
    definition.limits.max_pending_connects = 1;
    let route = definition.routes[0].id.clone();
    let config = WorkerConfig {
        definition,
        generation: 7,
        material: Default::default(),
        record_client_addresses: false,
        resources: Default::default(),
        uid: 65534,
        gid: 65534,
    };
    // A disposable ordinary child stands in for the worker; no sandbox or host mutation is needed.
    let child = std::process::Command::new("sleep")
        .arg("60")
        .spawn()
        .unwrap();
    let pid = child.id() as i32;
    let broker = Arc::new(PendingBroker::default());
    let cancel = CancellationToken::new();
    let packets = Arc::new(Mutex::new(PendingPackets::default()));
    let task = tokio::spawn(supervise(
        channel.clone(),
        cancel.clone(),
        packets.clone(),
        crate::launch::WorkerProcess::fixture(child),
        config,
        broker.clone(),
    ));
    let handle = WorkerHandle {
        channel: channel.clone(),
        cancel,
        task: Mutex::new(Some(task)),
        expiry: None,
        packets,
        next: AtomicU64::new(1),
        datagram_limit: 65507,
    };
    peer.send(
        &WorkerMessage::Connect {
            request_id: 1,
            route_id: route.clone(),
            generation: 7,
        },
        None,
    )
    .await
    .unwrap();
    tokio::time::timeout(Duration::from_secs(1), broker.started.notified())
        .await
        .unwrap();
    peer.send(
        &WorkerMessage::Connect {
            request_id: 2,
            route_id: route,
            generation: 7,
        },
        None,
    )
    .await
    .unwrap();
    // Wait until the supervisor consumes the second request and enters its inline rejection.
    tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            let mut byte = 0u8;
            let count = unsafe {
                libc::recv(
                    channel.0.get_ref().as_raw_fd(),
                    (&mut byte as *mut u8).cast(),
                    1,
                    libc::MSG_PEEK | libc::MSG_DONTWAIT,
                )
            };
            if count == -1 {
                assert_eq!(io::Error::last_os_error().kind(), io::ErrorKind::WouldBlock);
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    tokio::time::timeout(Duration::from_secs(2), handle.shutdown())
        .await
        .unwrap();
    assert_eq!(broker.released.load(Ordering::SeqCst), 1);
    let mut status = 0;
    assert_eq!(
        unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) },
        -1
    );
    assert_eq!(
        io::Error::last_os_error().raw_os_error(),
        Some(libc::ECHILD)
    );
}
