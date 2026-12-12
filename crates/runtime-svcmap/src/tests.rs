use super::state::{Context, Lease, Session, Target};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, atomic::AtomicBool},
    time::Duration,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::Semaphore;
use tokio_util::{sync::CancellationToken, task::TaskTracker};

fn target(vm: &str) -> Target {
    Target {
        cancel: CancellationToken::new(),
        tasks: TaskTracker::new(),
        vm_id: vm.into(),
        run_id: None,
        pid: 1,
        process_start: "1".into(),
        gateway: "10.0.0.1".parse().unwrap(),
        address: "10.0.0.2".parse().unwrap(),
        port: 80,
    }
}
async fn lease(
    target: Target,
    route: &str,
) -> (Lease, tokio::net::TcpStream, tokio::net::TcpStream) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let client = tokio::net::TcpStream::connect(listener.local_addr().unwrap())
        .await
        .unwrap();
    let server = listener.accept().await.unwrap().0.into_std().unwrap();
    let duplicate = server.try_clone().unwrap();
    (
        Lease {
            context: Context {
                id: "lease".into(),
                route_id: route.into(),
                target,
                started_at_ms: 0,
            },
            socket: server.into(),
            _permits: Vec::new(),
        },
        client,
        tokio::net::TcpStream::from_std(duplicate).unwrap(),
    )
}
async fn ensure_closed(stream: &mut tokio::net::TcpStream) {
    let mut byte = [0; 1];
    match tokio::time::timeout(Duration::from_secs(2), stream.read(&mut byte))
        .await
        .unwrap()
    {
        Ok(0) => {}
        Err(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::BrokenPipe
            ) => {}
        result => panic!("revoked connection remained usable: {result:?}"),
    }
}

// A map session whose database is unreachable, so every event write fails.
fn session(targets: BTreeMap<String, Target>, leases: BTreeMap<u64, Lease>) -> Session {
    Session {
        blocked_vms: Default::default(),
        id: "map".into(),
        owner: "owner".into(),
        definition: serde_json::from_value(serde_json::json!({"alias":"test",
            "listener":{"mode":"tcp","bind":{"address":"127.0.0.1","port":8080}},
            "routes":[{"id":"route","name":"route","guest_port":80}]}))
        .unwrap(),
        record_client_addresses: false,
        generation: 1,
        revision: 1.into(),
        targets: Mutex::new(targets),
        active: AtomicBool::new(true),
        cancel: CancellationToken::new(),
        tasks: TaskTracker::new(),
        db: firemage_queries::DatabaseConnection::default(),
        permits: Arc::new(Semaphore::new(2)),
        host_permits: Arc::new(Semaphore::new(2)),
        udp_host_permits: Arc::new(Semaphore::new(2)),
        leases: Mutex::new(leases),
        udp_budget: Default::default(),
        udp_contexts: Default::default(),
        closed: Default::default(),
        last_events: Default::default(),
        pending_events: Default::default(),
        worker_vms: None,
    }
}

#[tokio::test]
async fn removed_service_binding_closes_existing_socket_and_preserves_sibling_until_map_failure() {
    let removed = target("removed-vm");
    let retained = target("retained-vm");
    let (first, mut removed_peer, _removed_socket) = lease(removed.clone(), "removed").await;
    let (second, mut retained_peer, mut retained_socket) =
        lease(retained.clone(), "retained").await;
    let session = session(
        BTreeMap::from([
            ("removed".into(), removed.clone()),
            ("retained".into(), retained.clone()),
        ]),
        BTreeMap::from([(1, first), (2, second)]),
    );
    let spec = serde_json::from_value(serde_json::json!({"name":"removed-vm"})).unwrap();
    session.revoke_removed_services("removed-vm", &spec).await;
    assert!(removed.cancel.is_cancelled());
    assert!(!retained.cancel.is_cancelled());
    ensure_closed(&mut removed_peer).await;
    retained_socket.write_all(b"x").await.unwrap();
    let mut byte = [0; 1];
    retained_peer.read_exact(&mut byte).await.unwrap();
    assert_eq!(byte, *b"x");
    // A failed catalog reconciliation drains every remaining lease before publishing its error.
    session.revoke().await;
    assert!(retained.cancel.is_cancelled());
    ensure_closed(&mut retained_peer).await;
}

#[tokio::test]
async fn a_failed_event_write_reaches_the_vms_log() {
    const VM: &str = "0a1b2c3d-0000-4000-8000-00000000000a";
    let session = session(BTreeMap::new(), BTreeMap::new());
    let event = firemage_wire::ServiceEvent {
        id: 0,
        service_map_id: "map".into(),
        route_id: Some("route".into()),
        vm_id: Some(VM.into()),
        run_id: None,
        connection_id: "1".into(),
        generation: 1,
        protocol: "tcp".into(),
        state: "closed".into(),
        started_at_ms: 0,
        updated_at_ms: 0,
        bytes_in: 0,
        bytes_out: 0,
        client_address: None,
        hostname: None,
        method: None,
        path: None,
        status: None,
        termination: None,
    };
    session.pending_events.lock().unwrap().insert(1, event);
    let (_guard, recorded) = firemage_vm_log_layer::testing::record();
    session.flush_events().await;
    assert_eq!(
        recorded.for_vm(VM),
        vec![(
            firemage_vm_log_layer::VmLogSource::Service,
            "service event write failed".into()
        )]
    );
}
