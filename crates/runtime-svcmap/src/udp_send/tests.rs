use super::*;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, atomic::AtomicBool},
    time::Duration,
};
use tokio::sync::Semaphore;
use tokio_util::{sync::CancellationToken, task::TaskTracker};

#[tokio::test]
async fn blocked_and_replaced_targets_cannot_send_queued_datagrams() {
    let receiver = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let sender = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    sender
        .connect(receiver.local_addr().unwrap())
        .await
        .unwrap();
    let target = Target {
        cancel: CancellationToken::new(),
        tasks: TaskTracker::new(),
        vm_id: "vm".into(),
        run_id: Some("first".into()),
        pid: 1,
        process_start: "1".into(),
        gateway: "10.0.0.1".parse().unwrap(),
        address: "10.0.0.2".parse().unwrap(),
        port: 80,
    };
    let session = Session {
        blocked_vms: Default::default(),
        id: "map".into(),
        owner: "owner".into(),
        definition: serde_json::from_value(serde_json::json!({
            "alias":"test", "listener":{"mode":"udp","bind":{"address":"127.0.0.1","port":8080}},
            "routes":[{"id":"route","name":"route","guest_port":80}]
        }))
        .unwrap(),
        record_client_addresses: false,
        generation: 1,
        revision: 1.into(),
        targets: Mutex::new(BTreeMap::from([("route".into(), target.clone())])),
        active: AtomicBool::new(true),
        cancel: CancellationToken::new(),
        tasks: TaskTracker::new(),
        db: firemage_queries::DatabaseConnection::default(),
        permits: Arc::new(Semaphore::new(1)),
        host_permits: Arc::new(Semaphore::new(1)),
        udp_host_permits: Arc::new(Semaphore::new(1)),
        leases: Default::default(),
        udp_budget: Default::default(),
        udp_contexts: Default::default(),
        closed: Default::default(),
        last_events: Default::default(),
        pending_events: Default::default(),
        worker_vms: None,
    };
    session.blocked_vms.lock().unwrap().insert("vm".into());
    assert!(
        send(&session, &target, &sender, b"blocked", None)
            .await
            .is_err()
    );
    session.blocked_vms.lock().unwrap().clear();
    let mut replacement = target.clone();
    replacement.run_id = Some("second".into());
    replacement.cancel = CancellationToken::new();
    session
        .targets
        .lock()
        .unwrap()
        .insert("route".into(), replacement.clone());
    assert!(
        send(&session, &target, &sender, b"stale", None)
            .await
            .is_err()
    );
    assert_eq!(
        send(&session, &replacement, &sender, b"current", None)
            .await
            .unwrap(),
        7
    );
    let mut bytes = [0; 32];
    let length = tokio::time::timeout(Duration::from_secs(1), receiver.recv(&mut bytes))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&bytes[..length], b"current");
    assert_eq!(
        receiver.try_recv(&mut bytes).unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
    let blocked = session.blocked_vms.clone();
    assert!(
        std::thread::spawn(move || {
            let _guard = blocked.lock().unwrap();
            panic!("simulate a failed routing update");
        })
        .join()
        .is_err()
    );
    assert!(
        send(&session, &replacement, &sender, b"poisoned", None)
            .await
            .is_err()
    );
    assert!(session.cancel.is_cancelled());
    assert!(!session.active.load(Ordering::Acquire));
    assert_eq!(
        receiver.try_recv(&mut bytes).unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
}
