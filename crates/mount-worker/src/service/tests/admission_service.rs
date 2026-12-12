use super::*;
use std::io::Read;

#[test]
fn full_actor_queue_detach_cancels_retired_handshakes_and_preserves_peer_sync() {
    let source = tempfile::tempdir().unwrap();
    let guest = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let (mut service, guest_server) = service(
        source.path(),
        guest.path(),
        state.path(),
        true,
        Box::new(|_| Ok(false)),
    );
    service.definition.limits.max_streams = 2;
    service.coordinator.set_binding_generation("vm", 1);
    service.attachments.get_mut("vm").unwrap().frozen = true;
    let (socket, peer) = UnixDatagram::pair().unwrap();
    let client = crate::WorkerClient {
        socket: Arc::new(Mutex::new(crate::client::Transport {
            socket,
            failed: false,
            fence: None,
        })),
    };
    let worker = std::thread::spawn(move || crate::service_loop::run(peer, service));
    let (stream, mut stalled) = UnixStream::pair().unwrap();
    stalled
        .set_read_timeout(Some(crate::tests::SETTLE))
        .unwrap();
    let active = client
        .admit_attach_generation(
            "retiring".into(),
            "guest".into(),
            1,
            stream,
            Direction::Bidirectional,
            1,
            false,
        )
        .unwrap();
    assert!(stalled.read(&mut [0; 4096]).unwrap() > 0);
    let (stream, mut canceled_peer) = UnixStream::pair().unwrap();
    canceled_peer
        .set_read_timeout(Some(crate::tests::SETTLE))
        .unwrap();
    let queued = client
        .admit_attach_generation(
            "retiring".into(),
            "guest".into(),
            2,
            stream,
            Direction::Bidirectional,
            2,
            false,
        )
        .unwrap();
    let operation = firemage_mount_types::SyncOperation {
        run_token: "11111111-1111-4111-8111-111111111111".into(),
        binding_generation: 1,
        operation_id: "22222222-2222-4222-8222-222222222222".into(),
    };
    let sync = client
        .start_sync("vm", false, operation, false, Duration::from_secs(60))
        .unwrap();
    let error = client.admit_forget("unrelated").unwrap_err();
    assert!(crate::is_admission_deferred(&error));
    let started = Instant::now();
    client.detach("retiring").unwrap();
    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(canceled_peer.read(&mut [0; 1]).unwrap(), 0);
    assert!(matches!(
        client.poll_command(&active).unwrap(),
        Some(crate::CommandResult::Failed { .. })
    ));
    assert!(matches!(
        client.poll_command(&queued).unwrap(),
        Some(crate::CommandResult::Deferred {
            reason: crate::AdmissionReason::Revoked
        })
    ));
    let deadline = Instant::now() + crate::tests::SETTLE;
    loop {
        match client.poll_sync(&sync).unwrap() {
            Some(crate::SyncResult::Committed { .. }) => break,
            Some(result) => panic!("peer was disrupted: {result:?}"),
            None => assert!(Instant::now() < deadline),
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    client.acknowledge_sync(&sync).unwrap();
    assert_eq!(client.status().unwrap().attachments, 1);
    assert!(!client.is_failed());
    control::send(
        &client.socket.lock().unwrap().socket,
        &Command::Shutdown,
        None,
    )
    .unwrap();
    worker.join().unwrap().unwrap();
    let _ = guest_server.join().unwrap();
}
