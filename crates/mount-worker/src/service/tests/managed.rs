use super::*;
use firemage_mount_types::{Entry, Manifest, RelativePath, SyncOperation, SyncTicket};
use std::io::{Read, Write};

struct Reports {
    endpoint: FilesystemEndpoint,
    tickets: Arc<Mutex<Vec<SyncTicket>>>,
    fail_report: Arc<std::sync::atomic::AtomicBool>,
}
impl Endpoint for Reports {
    fn begin_sync(&mut self, operation: SyncOperation) -> io::Result<SyncTicket> {
        operation.ensure_valid().map_err(io::Error::other)?;
        Ok(SyncTicket {
            operation,
            captured_flush_token: Some("33333333-3333-4333-8333-333333333333".into()),
        })
    }
    fn report_committed(&mut self, ticket: &SyncTicket, _: u64) -> io::Result<()> {
        self.tickets.lock().unwrap().push(ticket.clone());
        if self.fail_report.load(std::sync::atomic::Ordering::Acquire) {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "guest commit report timed out",
            ));
        }
        Ok(())
    }
    fn scan(&mut self) -> io::Result<Manifest> {
        self.endpoint.scan()
    }
    fn read(
        &mut self,
        path: &RelativePath,
        entry: &Entry,
        output: &mut dyn Write,
    ) -> io::Result<()> {
        self.endpoint.read(path, entry, output)
    }
    fn apply(
        &mut self,
        path: &RelativePath,
        expected: Option<&Entry>,
        desired: &Entry,
        input: &mut dyn Read,
    ) -> io::Result<Entry> {
        self.endpoint.apply(path, expected, desired, input)
    }
    fn remove(&mut self, path: &RelativePath, expected: &Entry) -> io::Result<()> {
        self.endpoint.remove(path, expected)
    }
}
#[test]
fn periodic_and_compatibility_sync_refresh_tickets_without_legacy_thaw() {
    let source = tempfile::tempdir().unwrap();
    let guest = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let (mut service, old_guest) = service(
        source.path(),
        guest.path(),
        state.path(),
        true,
        Box::new(|_| Ok(false)),
    );
    let tickets = Arc::new(Mutex::new(Vec::new()));
    let fail_report = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let endpoint = Reports {
        endpoint: FilesystemEndpoint::open(guest.path(), Limits::default(), Permissions::default())
            .unwrap(),
        tickets: tickets.clone(),
        fail_report: fail_report.clone(),
    };
    let (client, server) = UnixStream::pair().unwrap();
    let guest_server = std::thread::spawn(move || {
        firemage_mount_protocol::serve(
            server,
            Limits::default(),
            |_, _| Ok(Box::new(endpoint)),
            |action| {
                assert!(
                    matches!(action, BarrierAction::StatusFrozen),
                    "managed sync used legacy workload control"
                );
                Ok(true)
            },
        )
    });
    service.attachments.get_mut("vm").unwrap().endpoint = FilteredEndpoint::new(
        RemoteEndpoint::connect(client, "guest".into(), 7, Limits::default()).unwrap(),
        &[],
    )
    .unwrap();
    assert!(old_guest.join().unwrap().is_err());
    service.coordinator.set_binding_generation("vm", 1);
    std::fs::write(source.path().join("first"), b"initial").unwrap();
    service
        .sync_operation(
            &Command::Sync {
                id: "vm".into(),
                restore: false,
            },
            SyncOperation {
                run_token: "11111111-1111-4111-8111-111111111111".into(),
                binding_generation: 1,
                operation_id: "22222222-2222-4222-8222-222222222222".into(),
            },
        )
        .unwrap();
    assert_eq!(tickets.lock().unwrap().len(), 1);
    std::fs::write(guest.path().join("final"), b"flush").unwrap();
    service.freeze_sync("vm").unwrap();
    assert!(service.attachments["vm"].frozen);
    assert_eq!(
        std::fs::read(source.path().join("final")).unwrap(),
        b"flush"
    );
    service
        .command(
            Command::Sync {
                id: "vm".into(),
                restore: true,
            },
            None,
        )
        .unwrap();
    service.attachments.get_mut("vm").unwrap().frozen = false;
    std::fs::write(source.path().join("periodic"), b"new").unwrap();
    service.tick();
    let reports = tickets.lock().unwrap();
    assert_eq!(reports.len(), 4);
    assert_eq!(
        reports
            .iter()
            .map(|ticket| &ticket.operation.operation_id)
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        4
    );
    assert!(reports.iter().all(|ticket| ticket.operation.run_token
        == reports[0].operation.run_token
        && ticket.captured_flush_token.is_some()));
    drop(reports);
    fail_report.store(true, std::sync::atomic::Ordering::Release);
    std::fs::write(source.path().join("failed-report"), b"durable local copy").unwrap();
    let context = firemage_mount_sync::OperationContext::new(&Limits::default(), None).unwrap();
    service.coordinator.set_operation_context(Some(context));
    service.tick();
    let diagnostic = &service.status().diagnostics["vm"];
    assert!(!diagnostic.scan_complete);
    assert!(
        diagnostic
            .error
            .as_deref()
            .unwrap()
            .contains("guest commit report timed out")
    );
    assert_eq!(
        diagnostic.activity.as_ref().unwrap().phase,
        firemage_mount_types::SyncPhase::Committing
    );
    drop(service);
    assert!(guest_server.join().unwrap().is_err());
}

struct DeferredSource {
    endpoint: FilesystemEndpoint,
    blocked: Arc<std::sync::atomic::AtomicBool>,
    capture: bool,
    deferred: Vec<RelativePath>,
}
impl Endpoint for DeferredSource {
    fn scan(&mut self) -> io::Result<Manifest> {
        let mut tree = self.endpoint.scan()?;
        self.deferred.clear();
        if !self.capture && self.blocked.load(std::sync::atomic::Ordering::Acquire) {
            let root = RelativePath::new(b"output").unwrap();
            tree.retain(|path, _| path != &root && !path.is_descendant_of(&root));
            self.deferred.push(root);
        }
        Ok(tree)
    }
    fn skipped(&self) -> &[RelativePath] {
        &self.deferred
    }
    fn deferred_paths(&self) -> &[RelativePath] {
        &self.deferred
    }
    fn read(
        &mut self,
        path: &RelativePath,
        entry: &Entry,
        output: &mut dyn Write,
    ) -> io::Result<()> {
        if self.capture
            && self.blocked.load(std::sync::atomic::Ordering::Acquire)
            && path.as_bytes() == b"output/input"
        {
            return Err(firemage_mount_sync::changed("input changed during capture"));
        }
        self.endpoint.read(path, entry, output)
    }
    fn apply(
        &mut self,
        path: &RelativePath,
        expected: Option<&Entry>,
        desired: &Entry,
        input: &mut dyn Read,
    ) -> io::Result<Entry> {
        self.endpoint.apply(path, expected, desired, input)
    }
    fn remove(&mut self, path: &RelativePath, expected: &Entry) -> io::Result<()> {
        self.endpoint.remove(path, expected)
    }
}

#[test]
fn deferred_pass_keeps_completion_and_flush_unacknowledged_until_periodic_retry() {
    for capture in [false, true] {
        let source = tempfile::tempdir().unwrap();
        let guest = tempfile::tempdir().unwrap();
        let state = tempfile::tempdir().unwrap();
        for root in [source.path(), guest.path()] {
            std::fs::create_dir(root.join("output")).unwrap();
        }
        std::fs::write(source.path().join("output/input"), b"input").unwrap();
        std::fs::write(source.path().join("healthy"), b"healthy").unwrap();
        std::fs::write(guest.path().join("output/result"), b"result").unwrap();
        let (mut service, old_guest) = service(
            source.path(),
            guest.path(),
            state.path(),
            true,
            Box::new(|_| Ok(false)),
        );
        let blocked = Arc::new(std::sync::atomic::AtomicBool::new(true));
        service.source = Some(Box::new(DeferredSource {
            endpoint: FilesystemEndpoint::open(
                source.path(),
                Limits::default(),
                Permissions::default(),
            )
            .unwrap(),
            blocked: blocked.clone(),
            capture,
            deferred: Vec::new(),
        }));
        let tickets = Arc::new(Mutex::new(Vec::new()));
        let endpoint = Reports {
            endpoint: FilesystemEndpoint::open(
                guest.path(),
                Limits::default(),
                Permissions::default(),
            )
            .unwrap(),
            tickets: tickets.clone(),
            fail_report: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        };
        let (client, server) = UnixStream::pair().unwrap();
        client.set_read_timeout(Some(crate::tests::SETTLE)).unwrap();
        let guest_server = std::thread::spawn(move || {
            firemage_mount_protocol::serve(
                server,
                Limits::default(),
                |_, _| Ok(Box::new(endpoint)),
                |_| Ok(true),
            )
        });
        service.attachments.get_mut("vm").unwrap().endpoint = FilteredEndpoint::new(
            RemoteEndpoint::connect(client, "guest".into(), 7, Limits::default()).unwrap(),
            &[],
        )
        .unwrap();
        assert!(old_guest.join().unwrap().is_err());
        service.coordinator.set_binding_generation("vm", 1);
        let error = service
            .sync_operation(
                &Command::Sync {
                    id: "vm".into(),
                    restore: false,
                },
                SyncOperation {
                    run_token: "11111111-1111-4111-8111-111111111111".into(),
                    binding_generation: 1,
                    operation_id: "22222222-2222-4222-8222-222222222222".into(),
                },
            )
            .err()
            .expect("deferred pass cannot acknowledge completion");
        assert!(firemage_mount_sync::is_changed(&error));
        assert!(tickets.lock().unwrap().is_empty());
        assert_eq!(
            service.attachments["vm"].state,
            crate::AttachmentState::Retrying
        );
        assert!(!service.attachments["vm"].diagnostic.scan_complete);
        assert_eq!(
            std::fs::read(guest.path().join("healthy")).unwrap(),
            b"healthy"
        );
        assert!(!source.path().join("output/result").exists());

        blocked.store(false, std::sync::atomic::Ordering::Release);
        service.tick();
        assert_eq!(
            std::fs::read(source.path().join("output/result")).unwrap(),
            b"result"
        );
        assert_eq!(
            std::fs::read(guest.path().join("output/input")).unwrap(),
            b"input"
        );
        let reports = tickets.lock().unwrap();
        assert_eq!(reports.len(), 1);
        assert!(reports[0].captured_flush_token.is_some());
        assert_eq!(
            service.attachments["vm"].state,
            crate::AttachmentState::Live
        );
        drop(reports);
        drop(service);
        assert!(guest_server.join().unwrap().is_err());
    }
}
