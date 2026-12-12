use firemage_mount_protocol::{BarrierAction, RemoteEndpoint, serve_with_timeout, socket_timeout};
use firemage_mount_sync::{Endpoint, OperationContext, WorkInterruption, work_interruption_kind};
use firemage_mount_types::{Entry, Limits, Manifest, RelativePath, SyncOperation, SyncTicket};
use std::{
    io::{self, Read, Write},
    os::unix::net::UnixStream,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
};

struct CanceledPass {
    context: Option<OperationContext>,
    canceled: bool,
    scans: Arc<AtomicUsize>,
    reports: Arc<AtomicUsize>,
}

impl Endpoint for CanceledPass {
    fn set_operation_context(&mut self, context: Option<OperationContext>) {
        if self.canceled {
            return;
        }
        if context.is_none() {
            if let Some(context) = self.context.take() {
                context.cancel();
                self.canceled = true;
            }
        } else {
            self.context = context;
        }
    }
    fn scan(&mut self) -> io::Result<Manifest> {
        self.scans.fetch_add(1, Ordering::SeqCst);
        Ok(Manifest::new())
    }
    fn report_committed(&mut self, ticket: &SyncTicket, _: u64) -> io::Result<()> {
        self.reports.fetch_add(1, Ordering::SeqCst);
        ticket.ensure_valid().map_err(io::Error::other)
    }
    fn read(&mut self, _: &RelativePath, _: &Entry, _: &mut dyn Write) -> io::Result<()> {
        unreachable!()
    }
    fn apply(
        &mut self,
        _: &RelativePath,
        _: Option<&Entry>,
        _: &Entry,
        _: &mut dyn Read,
    ) -> io::Result<Entry> {
        unreachable!()
    }
    fn remove(&mut self, _: &RelativePath, _: &Entry) -> io::Result<()> {
        unreachable!()
    }
}

struct Session {
    remote: RemoteEndpoint<UnixStream>,
    server: thread::JoinHandle<io::Result<()>>,
    scans: Arc<AtomicUsize>,
    reports: Arc<AtomicUsize>,
}

fn session() -> Session {
    let (client, server) = UnixStream::pair().unwrap();
    let scans = Arc::new(AtomicUsize::new(0));
    let reports = Arc::new(AtomicUsize::new(0));
    let endpoint = CanceledPass {
        context: None,
        canceled: false,
        scans: scans.clone(),
        reports: reports.clone(),
    };
    let server = thread::spawn(move || {
        serve_with_timeout(
            server,
            Limits::default(),
            |_, _| Ok(Box::new(endpoint)),
            |_| Ok(false),
            socket_timeout,
        )
    });
    Session {
        remote: RemoteEndpoint::connect_with_timeout(
            client,
            "retained".into(),
            7,
            Limits::default(),
            socket_timeout,
        )
        .unwrap(),
        server,
        scans,
        reports,
    }
}

fn operation(id: &str) -> SyncOperation {
    SyncOperation {
        run_token: "11111111-1111-1111-1111-111111111111".into(),
        binding_generation: 1,
        operation_id: id.into(),
    }
}

fn controls(remote: &mut RemoteEndpoint<UnixStream>) {
    assert!(remote.is_dirty().unwrap());
    for action in [
        BarrierAction::Ready,
        BarrierAction::Freeze,
        BarrierAction::Thaw,
        BarrierAction::StatusFrozen,
    ] {
        assert!(!remote.barrier(action).unwrap());
    }
}

#[test]
fn controls_do_not_admit_scan_on_a_canceled_retained_pass() {
    let mut session = session();
    session
        .remote
        .begin_sync(operation("22222222-2222-2222-2222-222222222222"))
        .unwrap();
    controls(&mut session.remote);
    assert!(session.remote.scan().is_err());
    drop(session.remote);
    let error = session.server.join().unwrap().unwrap_err();
    assert_eq!(
        work_interruption_kind(&error),
        Some(WorkInterruption::Canceled)
    );
    assert_eq!(session.scans.load(Ordering::SeqCst), 0);
}

#[test]
fn controls_do_not_publish_commit_on_a_canceled_retained_pass() {
    let mut session = session();
    let ticket = session
        .remote
        .begin_sync(operation("22222222-2222-2222-2222-222222222222"))
        .unwrap();
    controls(&mut session.remote);
    assert!(session.remote.report_committed(&ticket, 1).is_err());
    drop(session.remote);
    let error = session.server.join().unwrap().unwrap_err();
    assert_eq!(
        work_interruption_kind(&error),
        Some(WorkInterruption::Canceled)
    );
    assert_eq!(session.reports.load(Ordering::SeqCst), 0);
}

#[test]
fn fresh_begin_after_controls_admits_data_and_commit_on_the_same_stream() {
    let mut session = session();
    session
        .remote
        .begin_sync(operation("22222222-2222-2222-2222-222222222222"))
        .unwrap();
    controls(&mut session.remote);
    let ticket = session
        .remote
        .begin_sync(operation("33333333-3333-3333-3333-333333333333"))
        .unwrap();
    assert!(session.remote.scan().unwrap().is_empty());
    session.remote.report_committed(&ticket, 1).unwrap();
    assert!(session.remote.scan().unwrap().is_empty());
    drop(session.remote);
    assert!(session.server.join().unwrap().is_err());
    assert_eq!(session.scans.load(Ordering::SeqCst), 2);
    assert_eq!(session.reports.load(Ordering::SeqCst), 1);
}
