use super::*;
use firemage_mount_types::{Entry, Manifest, RelativePath, SyncOperation, SyncTicket};
use std::{
    io::{Read, Write},
    sync::{atomic::Ordering, mpsc},
};

struct Gated {
    filesystem: FilesystemEndpoint,
    blocked: Arc<AtomicBool>,
    entered: mpsc::Sender<()>,
    release: mpsc::Receiver<()>,
    reports: Arc<Mutex<Vec<u64>>>,
}
impl Endpoint for Gated {
    fn begin_sync(&mut self, operation: SyncOperation) -> io::Result<SyncTicket> {
        Ok(SyncTicket {
            operation,
            captured_flush_token: None,
        })
    }
    fn report_committed(&mut self, _: &SyncTicket, revision: u64) -> io::Result<()> {
        self.reports.lock().unwrap().push(revision);
        Ok(())
    }
    fn scan(&mut self) -> io::Result<Manifest> {
        if self.blocked.swap(false, Ordering::AcqRel) {
            self.entered.send(()).map_err(io::Error::other)?;
            self.release
                .recv_timeout(crate::tests::SETTLE)
                .map_err(io::Error::other)?;
        }
        self.filesystem.scan()
    }
    fn read(
        &mut self,
        path: &RelativePath,
        entry: &Entry,
        output: &mut dyn Write,
    ) -> io::Result<()> {
        self.filesystem.read(path, entry, output)
    }
    fn apply(
        &mut self,
        path: &RelativePath,
        expected: Option<&Entry>,
        desired: &Entry,
        input: &mut dyn Read,
    ) -> io::Result<Entry> {
        self.filesystem.apply(path, expected, desired, input)
    }
    fn remove(&mut self, path: &RelativePath, expected: &Entry) -> io::Result<()> {
        self.filesystem.remove(path, expected)
    }
}

struct Stop {
    client: crate::WorkerClient,
    release: mpsc::Sender<()>,
}
impl Drop for Stop {
    fn drop(&mut self) {
        let _ = self.release.send(());
        let _ = control::send(
            &self.client.socket.lock().unwrap().socket,
            &Command::Shutdown,
            None,
        );
    }
}
fn operation(number: u32) -> SyncOperation {
    SyncOperation {
        run_token: "11111111-1111-4111-8111-111111111111".into(),
        binding_generation: 1,
        operation_id: format!("{number:08x}-2222-4222-8222-222222222222"),
    }
}
fn source_stream(
    source: &Path,
    epoch: u64,
) -> (UnixStream, std::thread::JoinHandle<io::Result<()>>) {
    let endpoint = FilesystemEndpoint::open(source, Limits::default(), Permissions::default())
        .unwrap()
        .with_tree_identity("0123456789abcdef0123456789abcdef".into());
    let (local, peer) = UnixStream::pair().unwrap();
    let task = std::thread::spawn(move || {
        firemage_mount_protocol::serve_with_timeout(
            peer,
            Limits::default(),
            move |id, got| {
                assert_eq!((id, got), ("source", epoch));
                Ok(Box::new(endpoint))
            },
            |_| Ok(false),
            firemage_mount_protocol::socket_timeout,
        )
    });
    (local, task)
}
fn unblocked_guest(
    guest: &Path,
    reports: Arc<Mutex<Vec<u64>>>,
) -> (UnixStream, std::thread::JoinHandle<io::Result<()>>) {
    let (entered, _) = mpsc::channel();
    let (_, release) = mpsc::channel();
    let endpoint = Gated {
        filesystem: FilesystemEndpoint::open(guest, Limits::default(), Permissions::default())
            .unwrap(),
        blocked: Arc::new(AtomicBool::new(false)),
        entered,
        release,
        reports,
    };
    let (local, peer) = UnixStream::pair().unwrap();
    let task = std::thread::spawn(move || {
        firemage_mount_protocol::serve_with_timeout(
            peer,
            Limits::default(),
            |_, _| Ok(Box::new(endpoint)),
            |_| Ok(false),
            firemage_mount_protocol::socket_timeout,
        )
    });
    (local, task)
}
fn wait_result(client: &crate::WorkerClient, key: &str) -> crate::SyncResult {
    let deadline = Instant::now() + crate::tests::SETTLE;
    loop {
        if let Some(result) = client.poll_sync(key).unwrap() {
            return result;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn source_disconnect_during_guest_rpc_requires_fresh_attachment() {
    let source = tempfile::tempdir().unwrap();
    let guest = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let sibling = tempfile::tempdir().unwrap();
    std::fs::write(source.path().join("input"), b"initial\n").unwrap();
    let (mut service, old_guest) = service(
        source.path(),
        guest.path(),
        state.path(),
        false,
        Box::new(|_| Ok(false)),
    );
    let blocked = Arc::new(AtomicBool::new(false));
    let reports = Arc::new(Mutex::new(Vec::new()));
    let (entered, waiting) = mpsc::channel();
    let (release, released) = mpsc::channel();
    let endpoint = Gated {
        filesystem: FilesystemEndpoint::open(
            guest.path(),
            Limits::default(),
            Permissions::default(),
        )
        .unwrap(),
        blocked: blocked.clone(),
        entered,
        release: released,
        reports: reports.clone(),
    };
    let (local, peer) = UnixStream::pair().unwrap();
    let old_stream = local.try_clone().unwrap();
    let guest_server = std::thread::spawn(move || {
        firemage_mount_protocol::serve_with_timeout(
            peer,
            Limits::default(),
            |_, _| Ok(Box::new(endpoint)),
            |_| Ok(false),
            firemage_mount_protocol::socket_timeout,
        )
    });
    service.attachments.get_mut("vm").unwrap().endpoint = FilteredEndpoint::new(
        RemoteEndpoint::connect_with_timeout(
            local,
            "guest".into(),
            7,
            Limits::default(),
            firemage_mount_protocol::socket_timeout,
        )
        .unwrap(),
        &[],
    )
    .unwrap();
    assert!(old_guest.join().unwrap().is_err());
    let (stream, source_server) = source_stream(source.path(), 1);
    service
        .command(
            Command::Source {
                binding: "source".into(),
                epoch: 1,
                identity: Some("0123456789abcdef0123456789abcdef".into()),
                rebind: false,
            },
            Some(stream.into()),
        )
        .unwrap();
    service.coordinator.set_binding_generation("vm", 1);
    service
        .sync_operation(
            &Command::Sync {
                id: "vm".into(),
                restore: false,
            },
            operation(1),
        )
        .unwrap();
    let sibling_reports = Arc::new(Mutex::new(Vec::new()));
    let (stream, sibling_server) = unblocked_guest(sibling.path(), sibling_reports.clone());
    let sibling_lease = stream.try_clone().unwrap();
    service
        .command(
            Command::Attach {
                id: "sibling".into(),
                generation: 1,
                binding: "sibling".into(),
                epoch: 9,
                direction: Direction::Bidirectional,
            },
            Some(stream.into()),
        )
        .unwrap();
    service
        .sync_operation(
            &Command::Sync {
                id: "sibling".into(),
                restore: false,
            },
            operation(10),
        )
        .unwrap();
    service.attachments.get_mut("sibling").unwrap().frozen = true;
    let baseline: Vec<_> = std::fs::read_dir(state.path().join("baselines"))
        .unwrap()
        .map(|entry| {
            let path = entry.unwrap().path();
            (path.clone(), std::fs::read(path).unwrap())
        })
        .collect();
    assert_eq!(*reports.lock().unwrap(), [1]);
    let (socket, server) = UnixDatagram::pair().unwrap();
    socket.set_read_timeout(Some(crate::tests::SETTLE)).unwrap();
    let client = crate::WorkerClient {
        socket: Arc::new(Mutex::new(crate::client::Transport {
            socket,
            failed: false,
            fence: None,
        })),
    };
    let stop = Stop {
        client: client.clone(),
        release: release.clone(),
    };
    let actor = std::thread::spawn(move || crate::service_loop::run(server, service));
    blocked.store(true, Ordering::Release);
    let key = client
        .start_sync("vm", false, operation(2), false, crate::tests::SETTLE)
        .unwrap();
    waiting.recv_timeout(crate::tests::SETTLE).unwrap();
    client.disconnect_source(1).unwrap();
    release.send(()).unwrap();
    assert!(matches!(
        client.poll_sync(&key).unwrap(),
        Some(crate::SyncResult::Failed { .. })
    ));
    let (stream, reconnected_source) = source_stream(source.path(), 2);
    client
        .set_source(
            stream,
            "source".into(),
            2,
            Some("0123456789abcdef0123456789abcdef".into()),
            false,
        )
        .unwrap();
    let deadline = Instant::now() + crate::tests::SETTLE;
    let status = loop {
        let status = client.status().unwrap();
        if status.attachment_states["vm"] != crate::AttachmentState::Retrying {
            break status;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(20));
    };
    eprintln!(
        "source epoch={} connected={} attachment={:?} error={:?}",
        status.source_epoch,
        status.source_connected,
        status.attachment_states["vm"],
        status.attachment_errors
    );
    assert_eq!(status.source_epoch, 2);
    assert!(status.source_connected && !status.source_failed);
    assert_eq!(
        status.attachment_states["vm"],
        crate::AttachmentState::Disconnected
    );
    assert_eq!(
        status.attachment_states["sibling"],
        crate::AttachmentState::Live
    );
    assert_eq!(*sibling_reports.lock().unwrap(), [2]);
    assert_eq!(
        std::fs::read(sibling.path().join("input")).unwrap(),
        b"initial\n"
    );
    assert_eq!(*reports.lock().unwrap(), [1]);
    for (path, bytes) in &baseline {
        assert_eq!(&std::fs::read(path).unwrap(), bytes);
    }
    old_stream.shutdown(std::net::Shutdown::Both).unwrap();
    client.detach("vm").unwrap();
    assert_eq!(client.status().unwrap().attachments, 1);
    for (path, bytes) in &baseline {
        assert_eq!(&std::fs::read(path).unwrap(), bytes);
    }
    let before_state = std::fs::read(state.path().join("journal.json")).unwrap();
    let replacement_reports = Arc::new(Mutex::new(Vec::new()));
    let (stream, replacement_server) = unblocked_guest(guest.path(), replacement_reports.clone());
    client
        .attach_generation(
            "vm".into(),
            "guest".into(),
            11,
            stream,
            Direction::Bidirectional,
            1,
        )
        .unwrap();
    for (path, bytes) in &baseline {
        assert_eq!(&std::fs::read(path).unwrap(), bytes);
    }
    assert_eq!(
        std::fs::read(state.path().join("journal.json")).unwrap(),
        before_state
    );
    std::fs::write(source.path().join("input"), b"reconnected\n").unwrap();
    let key = client
        .start_sync("vm", false, operation(3), true, crate::tests::SETTLE)
        .unwrap();
    assert!(matches!(
        wait_result(&client, &key),
        crate::SyncResult::Committed { .. }
    ));
    assert_eq!(
        std::fs::read(guest.path().join("input")).unwrap(),
        b"reconnected\n"
    );
    assert!(!replacement_reports.lock().unwrap().is_empty());
    assert_eq!(*sibling_reports.lock().unwrap(), [2]);
    assert_eq!(
        std::fs::read(sibling.path().join("input")).unwrap(),
        b"initial\n"
    );
    assert!(
        !client
            .barrier("sibling", BarrierAction::StatusFrozen)
            .unwrap()
    );
    std::fs::write(guest.path().join("reply"), b"reconnected\n").unwrap();
    let key = client
        .start_sync("vm", false, operation(4), true, crate::tests::SETTLE)
        .unwrap();
    let crate::SyncResult::Committed { revision } = wait_result(&client, &key) else {
        panic!("fresh guest reply did not commit");
    };
    assert!(revision > 2);
    assert_eq!(
        std::fs::read(source.path().join("reply")).unwrap(),
        b"reconnected\n"
    );
    std::fs::write(sibling.path().join("sibling"), b"same original stream\n").unwrap();
    let key = client
        .start_sync("sibling", false, operation(5), true, crate::tests::SETTLE)
        .unwrap();
    let crate::SyncResult::Committed {
        revision: sibling_revision,
    } = wait_result(&client, &key)
    else {
        panic!("original sibling stream did not commit");
    };
    assert!(sibling_revision >= revision);
    assert!(sibling_reports.lock().unwrap().len() > 1);
    assert_eq!(
        std::fs::read(source.path().join("sibling")).unwrap(),
        b"same original stream\n"
    );
    assert_eq!(
        client.status().unwrap().attachment_states["sibling"],
        crate::AttachmentState::Live
    );
    eprintln!(
        "same-generation fresh epoch11 committed both directions; sibling epoch9 made new progress; comparison state retained without Forget"
    );
    drop(stop);
    sibling_lease.shutdown(std::net::Shutdown::Both).unwrap();
    actor.join().unwrap().unwrap();
    let _ = guest_server.join().unwrap();
    let _ = source_server.join().unwrap();
    let _ = reconnected_source.join().unwrap();
    let _ = sibling_server.join().unwrap();
    let _ = replacement_server.join().unwrap();
}

#[test]
fn source_transport_loss_retries_without_replacing_healthy_guest() {
    let source = tempfile::tempdir().unwrap();
    let guest = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let (mut service, guest_server) = service(
        source.path(),
        guest.path(),
        state.path(),
        false,
        Box::new(|_| Ok(false)),
    );
    let (stream, source_server) = source_stream(source.path(), 1);
    let shutdown = stream.try_clone().unwrap();
    service
        .command(
            Command::Source {
                binding: "source".into(),
                epoch: 1,
                identity: Some("0123456789abcdef0123456789abcdef".into()),
                rebind: false,
            },
            Some(stream.into()),
        )
        .unwrap();
    shutdown.shutdown(std::net::Shutdown::Both).unwrap();
    assert!(service.sync("vm", false).is_err());
    assert_eq!(
        service.attachments["vm"].state,
        crate::AttachmentState::Retrying
    );
    assert!(
        !service
            .attachments
            .get_mut("vm")
            .unwrap()
            .endpoint
            .inner_mut()
            .is_reconnect_required()
    );
    service.source.take();
    assert!(service.sync("vm", false).is_err());
    assert_eq!(
        service.attachments["vm"].state,
        crate::AttachmentState::Retrying
    );
    service
        .attachments
        .get_mut("vm")
        .unwrap()
        .endpoint
        .is_dirty()
        .unwrap();
    let attachment = service.attachments.get_mut("vm").unwrap();
    attachment.state = crate::AttachmentState::Failed;
    attachment.error = Some("invalid binding generation".into());
    assert!(service.sync("vm", false).is_err());
    assert_eq!(
        service.attachments["vm"].state,
        crate::AttachmentState::Failed
    );
    assert_eq!(
        service.attachments["vm"].error.as_deref(),
        Some("invalid binding generation")
    );
    drop(service);
    let _ = guest_server.join().unwrap();
    let _ = source_server.join().unwrap();
}

#[test]
fn actual_forget_acknowledgement_precedes_failed_attach_and_preserves_retry_progress() {
    let source = tempfile::tempdir().unwrap();
    let guest = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    std::fs::write(source.path().join("input"), b"before reset\n").unwrap();
    let (mut service, guest_server) = service(
        source.path(),
        guest.path(),
        state.path(),
        true,
        Box::new(|_| Ok(false)),
    );
    service.sync("vm", false).unwrap();
    service.attachments.get_mut("vm").unwrap().frozen = true;
    let baseline = state.path().join("baselines");
    assert!(std::fs::read_dir(&baseline).unwrap().next().is_some());
    let (socket, server) = UnixDatagram::pair().unwrap();
    socket.set_read_timeout(Some(crate::tests::SETTLE)).unwrap();
    let client = crate::WorkerClient {
        socket: Arc::new(Mutex::new(crate::client::Transport {
            socket,
            failed: false,
            fence: None,
        })),
    };
    let (release, _) = mpsc::channel();
    let stop = Stop {
        client: client.clone(),
        release,
    };
    let actor = std::thread::spawn(move || crate::service_loop::run(server, service));
    let wait = |key: &str| {
        let deadline = Instant::now() + crate::tests::SETTLE;
        loop {
            if let Some(result) = client.poll_command(key).unwrap() {
                break result;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    let reset = client.admit_forget("vm").unwrap();
    assert!(matches!(wait(&reset), crate::CommandResult::Done));
    assert!(std::fs::read_dir(&baseline).unwrap().next().is_none());
    let (stream, peer) = UnixStream::pair().unwrap();
    drop(peer);
    let attach = client
        .admit_attach_generation(
            "vm".into(),
            "guest".into(),
            2,
            stream,
            Direction::Bidirectional,
            1,
            true,
        )
        .unwrap();
    assert!(matches!(wait(&attach), crate::CommandResult::Failed { .. }));
    assert!(std::fs::read_dir(&baseline).unwrap().next().is_none());
    std::fs::write(source.path().join("input"), b"retry progress\n").unwrap();
    let revision = client.sync("vm", crate::tests::SETTLE).unwrap();
    assert!(revision > 1);
    assert_eq!(
        std::fs::read(guest.path().join("input")).unwrap(),
        b"retry progress\n"
    );
    assert!(std::fs::read_dir(&baseline).unwrap().next().is_some());
    eprintln!(
        "real admitted Forget acknowledged; failed Attach retained healthy stream; retry rebuilt baseline with exact progress"
    );
    drop(stop);
    actor.join().unwrap().unwrap();
    let _ = guest_server.join().unwrap();
}

#[test]
fn blocking_reattach_waits_for_idle_detach_cleanup_without_interrupting_peer() {
    let source = tempfile::tempdir().unwrap();
    let guest = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let sibling = tempfile::tempdir().unwrap();
    let (mut service, original_guest) = service(
        source.path(),
        guest.path(),
        state.path(),
        true,
        Box::new(|_| Ok(false)),
    );
    let blocked = Arc::new(AtomicBool::new(true));
    let (entered, waiting) = mpsc::channel();
    let (release, released) = mpsc::channel();
    let endpoint = Gated {
        filesystem: FilesystemEndpoint::open(
            guest.path(),
            Limits::default(),
            Permissions::default(),
        )
        .unwrap(),
        blocked,
        entered,
        release: released,
        reports: Default::default(),
    };
    let (local, peer) = UnixStream::pair().unwrap();
    let guest_server = std::thread::spawn(move || {
        firemage_mount_protocol::serve_with_timeout(
            peer,
            Limits::default(),
            |_, _| Ok(Box::new(endpoint)),
            |_| Ok(false),
            firemage_mount_protocol::socket_timeout,
        )
    });
    service.attachments.get_mut("vm").unwrap().endpoint = FilteredEndpoint::new(
        RemoteEndpoint::connect_with_timeout(
            local,
            "guest".into(),
            7,
            Limits::default(),
            firemage_mount_protocol::socket_timeout,
        )
        .unwrap(),
        &[],
    )
    .unwrap();
    assert!(original_guest.join().unwrap().is_err());
    service.coordinator.set_binding_generation("vm", 1);
    let (stream, sibling_server) = unblocked_guest(sibling.path(), Default::default());
    service
        .command(
            Command::Attach {
                id: "sibling".into(),
                generation: 1,
                binding: "sibling".into(),
                epoch: 9,
                direction: Direction::Bidirectional,
            },
            Some(stream.into()),
        )
        .unwrap();
    let (socket, server) = UnixDatagram::pair().unwrap();
    socket.set_read_timeout(Some(crate::tests::SETTLE)).unwrap();
    let client = crate::WorkerClient {
        socket: Arc::new(Mutex::new(crate::client::Transport {
            socket,
            failed: false,
            fence: None,
        })),
    };
    let stop = Stop {
        client: client.clone(),
        release: release.clone(),
    };
    let actor = std::thread::spawn(move || crate::service_loop::run(server, service));
    let key = client
        .start_sync("vm", false, operation(80), true, crate::tests::SETTLE)
        .unwrap();
    waiting.recv_timeout(crate::tests::SETTLE).unwrap();
    let started = Instant::now();
    assert!(matches!(
        client
            .exchange(
                Command::Detach {
                    id: "sibling".into()
                },
                None
            )
            .unwrap(),
        Reply::Done
    ));
    assert!(started.elapsed() < Duration::from_secs(1));
    assert!(
        !client
            .status()
            .unwrap()
            .attachment_states
            .contains_key("sibling")
    );
    let reports = Arc::new(Mutex::new(Vec::new()));
    let (stream, replacement_server) = unblocked_guest(sibling.path(), reports.clone());
    let attach = client
        .admit_attach_generation(
            "sibling".into(),
            "sibling".into(),
            10,
            stream,
            Direction::Bidirectional,
            1,
            true,
        )
        .unwrap();
    assert!(client.poll_command(&attach).unwrap().is_none());
    release.send(()).unwrap();
    assert!(matches!(
        wait_result(&client, &key),
        crate::SyncResult::Committed { .. }
    ));
    client.acknowledge_sync(&key).unwrap();
    let deadline = Instant::now() + crate::tests::SETTLE;
    loop {
        match client.poll_command(&attach).unwrap() {
            Some(crate::CommandResult::Done) => break,
            Some(result) => panic!("replacement attachment failed: {result:?}"),
            None => assert!(Instant::now() < deadline),
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    std::fs::write(sibling.path().join("reply"), b"reattached\n").unwrap();
    let key = client
        .start_sync("sibling", false, operation(81), true, crate::tests::SETTLE)
        .unwrap();
    assert!(matches!(
        wait_result(&client, &key),
        crate::SyncResult::Committed { .. }
    ));
    client.acknowledge_sync(&key).unwrap();
    assert_eq!(
        std::fs::read(source.path().join("reply")).unwrap(),
        b"reattached\n"
    );
    assert!(!reports.lock().unwrap().is_empty());
    let status = client.status().unwrap();
    assert_eq!(status.attachments, 2);
    assert_eq!(status.attachment_states["vm"], crate::AttachmentState::Live);
    assert_eq!(
        status.attachment_states["sibling"],
        crate::AttachmentState::Live
    );
    drop(stop);
    actor.join().unwrap().unwrap();
    let _ = guest_server.join();
    let _ = sibling_server.join();
    let _ = replacement_server.join();
}

struct SourceRun {
    client: crate::WorkerClient,
    actor: std::thread::JoinHandle<io::Result<()>>,
    servers: [std::thread::JoinHandle<io::Result<()>>; 2],
    session: mpsc::Receiver<()>,
}

/// A source over `path` whose first scan waits for `release`.
fn gated_source(path: &Path, entered: mpsc::Sender<()>, release: mpsc::Receiver<()>) -> Gated {
    Gated {
        filesystem: FilesystemEndpoint::open(path, Limits::default(), Permissions::default())
            .unwrap(),
        blocked: Arc::new(AtomicBool::new(true)),
        entered,
        release,
        reports: Default::default(),
    }
}

/// Runs a worker on `endpoint` as its remote source; `session` fires when that session closes.
fn run_with_source(source: &Path, guest: &Path, state: &Path, endpoint: Gated) -> SourceRun {
    let (mut service, guest_server) = service(source, guest, state, false, Box::new(|_| Ok(false)));
    let (stream, peer) = UnixStream::pair().unwrap();
    let (closed, session) = mpsc::channel();
    let source_server = std::thread::spawn(move || {
        let result = firemage_mount_protocol::serve_with_timeout(
            peer,
            Limits::default(),
            |_, _| Ok(Box::new(endpoint)),
            |_| Ok(false),
            firemage_mount_protocol::socket_timeout,
        );
        let _ = closed.send(());
        result
    });
    service
        .command(
            Command::Source {
                binding: "source".into(),
                epoch: 1,
                identity: None,
                rebind: false,
            },
            Some(stream.into()),
        )
        .unwrap();
    service.coordinator.set_binding_generation("vm", 1);
    // A periodic pass would race the explicit pass into the gated scan.
    service.attachments.get_mut("vm").unwrap().frozen = true;
    let (socket, server) = UnixDatagram::pair().unwrap();
    socket.set_read_timeout(Some(crate::tests::SETTLE)).unwrap();
    let client = crate::WorkerClient {
        socket: Arc::new(Mutex::new(crate::client::Transport {
            socket,
            failed: false,
            fence: None,
        })),
    };
    let actor = std::thread::spawn(move || crate::service_loop::run(server, service));
    SourceRun {
        client,
        actor,
        servers: [guest_server, source_server],
        session,
    }
}

#[test]
fn canceled_source_rpc_closes_its_session_instead_of_retrying_it() {
    let source = tempfile::tempdir().unwrap();
    let guest = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    std::fs::write(source.path().join("input"), b"initial\n").unwrap();
    let (entered, waiting) = mpsc::channel();
    let (release, released) = mpsc::channel();
    let endpoint = gated_source(source.path(), entered, released);
    let SourceRun {
        client,
        actor,
        servers,
        session,
    } = run_with_source(source.path(), guest.path(), state.path(), endpoint);
    let stop = Stop {
        client: client.clone(),
        release: release.clone(),
    };
    let key = client
        .start_sync("vm", false, operation(90), false, crate::tests::SETTLE)
        .unwrap();
    waiting.recv_timeout(crate::tests::SETTLE).unwrap();
    client.cancel_sync(&key).unwrap();
    assert!(matches!(
        wait_result(&client, &key),
        crate::SyncResult::Failed { .. }
    ));
    client.acknowledge_sync(&key).unwrap();
    release.send(()).unwrap();
    // Closing the session makes its owner reconnect; the dead stream must not be retried.
    session
        .recv_timeout(crate::tests::SETTLE)
        .expect("interrupted source session stayed open");
    assert!(!client.status().unwrap().source_connected);
    let key = client
        .start_sync("vm", false, operation(91), false, crate::tests::SETTLE)
        .unwrap();
    let crate::SyncResult::Failed { failure } = wait_result(&client, &key) else {
        panic!("a pass without a source cannot commit");
    };
    assert_eq!(
        failure.kind,
        crate::FailureKind::SourceUnavailable,
        "{}",
        failure.message
    );
    drop(stop);
    actor.join().unwrap().unwrap();
    for server in servers {
        let _ = server.join();
    }
}

#[test]
fn a_source_poisoned_by_a_peer_failure_is_dropped() {
    let source = tempfile::tempdir().unwrap();
    let guest = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    std::fs::write(source.path().join("input"), b"initial\n").unwrap();
    // No release sender, so the first scan fails with a plain error the peer reports as Failed.
    let (entered, _waiting) = mpsc::channel();
    let endpoint = gated_source(source.path(), entered, mpsc::channel().1);
    let SourceRun {
        client,
        actor,
        servers,
        session: _,
    } = run_with_source(source.path(), guest.path(), state.path(), endpoint);
    let stop = Stop {
        client: client.clone(),
        release: mpsc::channel().0,
    };
    let key = client
        .start_sync("vm", false, operation(92), false, crate::tests::SETTLE)
        .unwrap();
    assert!(matches!(
        wait_result(&client, &key),
        crate::SyncResult::Failed { .. }
    ));
    client.acknowledge_sync(&key).unwrap();
    assert!(!client.status().unwrap().source_connected);
    let key = client
        .start_sync("vm", false, operation(93), false, crate::tests::SETTLE)
        .unwrap();
    let crate::SyncResult::Failed { failure } = wait_result(&client, &key) else {
        panic!("a pass without a source cannot commit");
    };
    assert!(!failure.message.contains("poisoned"), "{}", failure.message);
    drop(stop);
    actor.join().unwrap().unwrap();
    for server in servers {
        let _ = server.join();
    }
}
