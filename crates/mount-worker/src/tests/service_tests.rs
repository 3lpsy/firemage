use super::*;
use crate::{control, state::open_coordinator};
use firemage_mount_fs::FilesystemEndpoint;
use firemage_mount_types::{ConflictPolicy, Limits, MountSource, Permissions};
use std::sync::Mutex;
use std::time::Instant;
use std::{os::unix::net::UnixDatagram, path::Path};

type Barrier = Box<dyn FnMut(BarrierAction) -> io::Result<bool> + Send>;

#[path = "admission_service_tests.rs"]
mod admission_service_tests;
#[path = "diagnostic_resolution_tests.rs"]
mod diagnostic_resolution_tests;
#[path = "managed_tests.rs"]
mod managed_tests;
#[path = "reconnect_tests.rs"]
mod reconnect_tests;
#[path = "yield_tests.rs"]
mod yield_tests;

/// A service with one bidirectional attachment "vm" served from `guest` over a socket pair.
fn service(
    source: &Path,
    guest: &Path,
    state: &Path,
    connected: bool,
    barrier: Barrier,
) -> (Service, std::thread::JoinHandle<io::Result<()>>) {
    let (limits, permissions) = (Limits::default(), Permissions::default());
    let guest_endpoint =
        FilesystemEndpoint::open(guest, limits.clone(), permissions.clone()).unwrap();
    let (local, peer) = UnixStream::pair().unwrap();
    local.set_read_timeout(Some(crate::tests::SETTLE)).unwrap();
    let guest_limits = limits.clone();
    let guest_server = std::thread::spawn(move || {
        firemage_mount_protocol::serve(
            peer,
            guest_limits,
            |_, _| Ok(Box::new(guest_endpoint)),
            barrier,
        )
    });
    let remote = RemoteEndpoint::connect(local, "guest".into(), 1, limits.clone()).unwrap();
    let definition = MountDefinition {
        include: firemage_mount_types::default_include_patterns(),
        name: "busy-control".into(),
        source: MountSource::Local {
            path: source.to_string_lossy().into_owned(),
        },
        ignore: Vec::new(),
        conflict_policy: ConflictPolicy::HostWins,
        limits: limits.clone(),
        permissions: permissions.clone(),
    };
    let service = Service {
        actor: None,
        definition,
        source: connected.then(|| {
            Box::new(FilesystemEndpoint::open(source, limits.clone(), permissions).unwrap())
                as Box<dyn Endpoint>
        }),
        attachments: BTreeMap::from([(
            "vm".into(),
            Attachment {
                endpoint: FilteredEndpoint::new(remote, &[]).unwrap(),
                direction: Direction::Bidirectional,
                frozen: false,
                state: crate::AttachmentState::Live,
                error: None,
                operation: None,
                diagnostic: Default::default(),
            },
        )]),
        coordinator: Coordinator::open(state, limits, ConflictPolicy::HostWins).unwrap(),
        error: None,
        source_epoch: 0,
        source_failed: Arc::new(AtomicBool::new(false)),
        source_audit: Instant::now(),
        cursor: 0,
        source_pending: BTreeSet::new(),
    };
    (service, guest_server)
}

#[test]
fn continuous_status_requests_do_not_starve_file_synchronization() {
    let source = tempfile::tempdir().unwrap();
    let guest = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    std::fs::write(source.path().join("message"), b"synchronized").unwrap();
    let (service, guest_server) = service(
        source.path(),
        guest.path(),
        state.path(),
        true,
        Box::new(|_| Ok(false)),
    );
    let (client, server) = UnixDatagram::pair().unwrap();
    // The tick's sync holds one reply; slow filesystems and busy runners stretch it past seconds.
    client
        .set_read_timeout(Some(Duration::from_secs(30)))
        .unwrap();
    let worker = std::thread::spawn(move || crate::service_loop::run(server, service));
    let deadline = Instant::now() + Duration::from_secs(30);
    let (mut replied, mut idle) = (Instant::now(), Duration::ZERO);
    // No filesystem calls here: a stalled check would idle the loop and let a broken one tick.
    loop {
        idle = idle.max(replied.elapsed());
        control::send(&client, &Command::Status, None).unwrap();
        let (reply, _): (Reply, _) = control::receive(&client).unwrap();
        replied = Instant::now();
        let Reply::Status(status) = reply else {
            panic!("expected a status reply");
        };
        if status.revision > 0 || replied >= deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    control::send(&client, &Command::Shutdown, None).unwrap();
    worker.join().unwrap().unwrap();
    let _ = guest_server.join().unwrap();
    // Requests never left the loop idle for its 1 s interval, so it synchronized while busy.
    assert!(
        idle < Duration::from_secs(1),
        "requests paused for {idle:?}"
    );
    assert_eq!(
        std::fs::read(guest.path().join("message")).unwrap(),
        b"synchronized"
    );
}

#[test]
fn guest_directory_kept_by_a_socket_keeps_the_session() {
    let source = tempfile::tempdir().unwrap();
    let guest = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    std::fs::create_dir(source.path().join("d")).unwrap();
    std::fs::write(source.path().join("d/f"), b"f").unwrap();
    let barrier = Box::new(|_| Ok(false));
    let (mut service, guest_server) =
        service(source.path(), guest.path(), state.path(), true, barrier);
    service.sync("vm", false).unwrap();
    let _socket = std::os::unix::net::UnixListener::bind(guest.path().join("d/sock")).unwrap();
    std::fs::remove_dir_all(source.path().join("d")).unwrap();
    service.sync("vm", false).unwrap();
    assert!(!guest.path().join("d/f").exists());
    std::fs::write(source.path().join("next"), b"next").unwrap();
    service.sync("vm", false).unwrap();
    assert!(guest.path().join("next").exists());
    drop(service);
    let _ = guest_server.join().unwrap();
}

#[test]
fn failed_freeze_sync_thaws_the_workload() {
    let source = tempfile::tempdir().unwrap();
    let guest = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let actions = Arc::new(Mutex::new(Vec::new()));
    let recorded = actions.clone();
    // The source is disconnected, so the sync after a successful freeze fails.
    let (mut service, guest_server) = service(
        source.path(),
        guest.path(),
        state.path(),
        false,
        Box::new(move |action| {
            recorded.lock().unwrap().push(format!("{action:?}"));
            Ok(matches!(action, BarrierAction::Freeze))
        }),
    );
    service.freeze_sync("vm").unwrap_err();
    assert_eq!(*actions.lock().unwrap(), ["Freeze", "Thaw"]);
    drop(service);
    let _ = guest_server.join().unwrap();
}

#[test]
fn interrupted_restore_preserves_current_source_then_accepts_new_guest_edits() {
    let source = tempfile::tempdir().unwrap();
    let guest = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    std::fs::write(source.path().join("file"), b"current host").unwrap();
    let (mut service, guest_server) = service(
        source.path(),
        guest.path(),
        state.path(),
        true,
        Box::new(|_| Ok(true)),
    );
    service.sync("vm", false).unwrap();
    std::fs::write(guest.path().join("file"), b"old snapshot").unwrap();
    let disconnected = service.source.take();
    assert!(service.sync("vm", true).is_err());
    service.source = disconnected;
    service.sync("vm", true).unwrap();
    assert_eq!(
        std::fs::read(source.path().join("file")).unwrap(),
        b"current host"
    );
    assert_eq!(
        std::fs::read(guest.path().join("file")).unwrap(),
        b"current host"
    );
    // Once restoration commits, edits made after a partial thaw use the new baseline.
    std::fs::write(guest.path().join("file"), b"new guest edit").unwrap();
    service.sync("vm", false).unwrap();
    assert_eq!(
        std::fs::read(source.path().join("file")).unwrap(),
        b"new guest edit"
    );
    drop(service);
    let _ = guest_server.join().unwrap();
}

#[test]
fn vm_to_host_restore_preserves_guest_authority_after_source_reconnect() {
    let source = tempfile::tempdir().unwrap();
    let guest = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    std::fs::write(source.path().join("file"), b"host edit").unwrap();
    std::fs::write(guest.path().join("file"), b"guest output").unwrap();
    let (mut service, guest_server) = service(
        source.path(),
        guest.path(),
        state.path(),
        true,
        Box::new(|_| Ok(true)),
    );
    service.attachments.get_mut("vm").unwrap().direction = Direction::VmToHost;
    let disconnected = service.source.take();
    assert!(service.sync("vm", true).is_err());
    service.source = disconnected;
    service.sync("vm", true).unwrap();
    assert_eq!(
        std::fs::read(source.path().join("file")).unwrap(),
        b"guest output"
    );
    assert_eq!(
        std::fs::read(guest.path().join("file")).unwrap(),
        b"guest output"
    );
    drop(service);
    let _ = guest_server.join().unwrap();
}

#[test]
fn state_that_does_not_open_answers_initialization_with_the_reason() {
    let state = tempfile::tempdir().unwrap();
    std::fs::write(state.path().join("journal.json"), b"[]").unwrap();
    let definition: MountDefinition = serde_json::from_value(serde_json::json!({
        "name": "lowered", "source": {"kind": "remote", "endpoint_id": "source"}
    }))
    .unwrap();
    let (socket, parent) = UnixDatagram::pair().unwrap();
    assert!(open_coordinator(&socket, state.path(), &definition, &[]).is_err());
    let (Reply::Error(reason), _) = control::receive(&parent).unwrap() else {
        panic!("expected an error reply");
    };
    assert!(
        reason.ends_with("raise the mount limits if they were lowered"),
        "{reason}"
    );
}

#[test]
fn cached_status_and_cancellation_stay_responsive_during_rate_limited_capture() {
    let source = tempfile::tempdir().unwrap();
    let guest = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    std::fs::write(source.path().join("large"), vec![9; 1024 * 1024]).unwrap();
    let (mut service, guest_server) = service(
        source.path(),
        guest.path(),
        state.path(),
        true,
        Box::new(|_| Ok(false)),
    );
    service.definition.limits.max_bytes_per_second = 64 * 1024;
    service.coordinator = Coordinator::open(
        state.path(),
        service.definition.limits.clone(),
        ConflictPolicy::HostWins,
    )
    .unwrap();
    service.coordinator.set_binding_generation("vm", 1);
    service.attachments.get_mut("vm").unwrap().frozen = true;
    let (client, server) = UnixDatagram::pair().unwrap();
    let client = crate::WorkerClient {
        socket: Arc::new(Mutex::new(crate::client::Transport {
            socket: client,
            failed: false,
            fence: None,
        })),
    };
    let worker = std::thread::spawn(move || crate::service_loop::run(server, service));
    let operation = firemage_mount_types::SyncOperation {
        run_token: "11111111-1111-4111-8111-111111111111".into(),
        binding_generation: 1,
        operation_id: "22222222-2222-4222-8222-222222222222".into(),
    };
    let key = client
        .start_sync("vm", false, operation, false, Duration::from_secs(60))
        .unwrap();
    std::thread::sleep(Duration::from_millis(250));
    let started = Instant::now();
    assert_eq!(client.status().unwrap().attachments, 1);
    assert!(started.elapsed() < Duration::from_millis(500));
    assert!(client.poll_sync(&key).unwrap().is_none());
    client.cancel_sync(&key).unwrap();
    let deadline = Instant::now() + crate::tests::SETTLE;
    loop {
        if matches!(
            client.poll_sync(&key).unwrap(),
            Some(crate::SyncResult::Failed { .. })
        ) {
            break;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!guest.path().join("large").exists());
    control::send(
        &client.socket.lock().unwrap().socket,
        &Command::Shutdown,
        None,
    )
    .unwrap();
    worker.join().unwrap().unwrap();
    let _ = guest_server.join().unwrap();
    assert!(!state.path().join("transfer.next").exists());
}

#[test]
fn consumed_sync_results_do_not_exhaust_admission_capacity() {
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
    service.definition.limits.max_streams = 1;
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
    for number in 1..=48 {
        let operation = firemage_mount_types::SyncOperation {
            run_token: "11111111-1111-4111-8111-111111111111".into(),
            binding_generation: 1,
            operation_id: format!("{number:08x}-2222-4222-8222-222222222222"),
        };
        let key = client
            .start_sync("vm", false, operation, true, Duration::from_secs(60))
            .unwrap();
        let deadline = Instant::now() + crate::tests::SETTLE;
        loop {
            match client.poll_sync(&key).unwrap() {
                Some(crate::SyncResult::Committed { .. }) => break,
                Some(result) => panic!("unexpected result: {result:?}"),
                None => assert!(Instant::now() < deadline),
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        client.acknowledge_sync(&key).unwrap();
        assert!(client.poll_sync(&key).is_err());
    }
    assert!(
        !client.is_failed(),
        "semantic lookup errors keep the control channel usable"
    );
    assert_eq!(client.status().unwrap().attachments, 1);
    control::send(
        &client.socket.lock().unwrap().socket,
        &Command::Shutdown,
        None,
    )
    .unwrap();
    worker.join().unwrap().unwrap();
    let _ = guest_server.join().unwrap();
}

#[test]
fn admitted_guest_handshake_is_cancelled_without_losing_an_existing_attachment() {
    let source = tempfile::tempdir().unwrap();
    let guest = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let (service, guest_server) = service(
        source.path(),
        guest.path(),
        state.path(),
        true,
        Box::new(|_| Ok(false)),
    );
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
    let key = client
        .admit_attach_generation(
            "second".into(),
            "guest".into(),
            7,
            stream,
            Direction::Bidirectional,
            1,
            true,
        )
        .unwrap();
    use std::io::Read;
    assert!(
        stalled.read(&mut [0; 4096]).unwrap() > 0,
        "actor never entered handshake"
    );
    assert!(client.poll_command(&key).unwrap().is_none());
    assert_eq!(client.status().unwrap().attachments, 1);
    client.cancel_command(&key).unwrap();
    let deadline = Instant::now() + crate::tests::SETTLE;
    loop {
        if let Some(result) = client.poll_command(&key).unwrap() {
            assert!(matches!(result, crate::CommandResult::Failed { .. }));
            break;
        }
        assert!(
            Instant::now() < deadline,
            "canceled actor did not acknowledge completion"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(client.status().unwrap().attachments, 1);
    assert!(!client.is_failed());
    control::send(
        &client.socket.lock().unwrap().socket,
        &Command::Shutdown,
        None,
    )
    .unwrap();
    worker.join().unwrap().unwrap();
    assert!(guest_server.join().unwrap().is_err());
}

#[test]
fn startup_applies_intermediate_ignores_before_reconciling_a_stopped_mount() {
    let state = tempfile::tempdir().unwrap();
    let source = tempfile::tempdir().unwrap();
    let guest = tempfile::tempdir().unwrap();
    std::fs::write(source.path().join("cache"), b"keep").unwrap();
    let endpoint = |path: &Path| {
        FilesystemEndpoint::open(path, Limits::default(), Permissions::default()).unwrap()
    };
    let mut coordinator =
        Coordinator::open(state.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
    coordinator.update_ignores(&[]).unwrap();
    coordinator
        .synchronize(
            "vm",
            &mut endpoint(source.path()),
            &mut endpoint(guest.path()),
            Direction::Bidirectional,
        )
        .unwrap();
    drop(coordinator);
    std::fs::remove_file(guest.path().join("cache")).unwrap();
    let definition: MountDefinition = serde_json::from_value(serde_json::json!({
        "name":"reinclude", "source":{"kind":"remote", "endpoint_id":"source"}
    }))
    .unwrap();
    let (socket, _) = UnixDatagram::pair().unwrap();
    let mut coordinator = open_coordinator(
        &socket,
        state.path(),
        &definition,
        &[
            firemage_mount_types::MountFilter {
                ignore: vec!["cache".into()],
                ..Default::default()
            },
            firemage_mount_types::MountFilter::default(),
        ],
    )
    .unwrap();
    coordinator
        .synchronize(
            "vm",
            &mut endpoint(source.path()),
            &mut endpoint(guest.path()),
            Direction::Bidirectional,
        )
        .unwrap();
    assert_eq!(std::fs::read(source.path().join("cache")).unwrap(), b"keep");
    assert_eq!(std::fs::read(guest.path().join("cache")).unwrap(), b"keep");
}
