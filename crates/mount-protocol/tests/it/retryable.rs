use firemage_mount_protocol::{RemoteEndpoint, serve_with_timeout, socket_timeout};
use firemage_mount_sync::{Endpoint, ObservedWork, OperationContext, changed, is_changed};
use firemage_mount_types::{
    Entry, EntryKind, Limits, Manifest, RelativePath, SyncOperation, SyncTicket,
};
use std::{
    io::{self, Read, Write},
    os::unix::net::UnixStream,
};
struct Racing {
    scans: usize,
    reads: usize,
    applies: usize,
    context: Option<OperationContext>,
    begun: bool,
}
fn path() -> RelativePath {
    RelativePath::new(b"file".to_vec()).unwrap()
}
fn entry() -> Entry {
    Entry {
        kind: EntryKind::File {
            size: 256 * 1024,
            digest: [7; 32],
        },
        mode: 0o644,
        xattrs: Default::default(),
        hardlink: None,
        modified_ns: None,
    }
}
impl Endpoint for Racing {
    fn set_operation_context(&mut self, context: Option<OperationContext>) {
        self.context = context;
    }
    fn begin_sync(&mut self, operation: SyncOperation) -> io::Result<SyncTicket> {
        operation.ensure_valid().map_err(io::Error::other)?;
        self.begun = true;
        Ok(SyncTicket {
            operation,
            captured_flush_token: None,
        })
    }
    fn scan(&mut self) -> io::Result<Manifest> {
        self.scans += 1;
        let work = ObservedWork {
            entries: 1,
            bytes: 4096,
        };
        if self.scans == 1 {
            if self.begun {
                let context = self.context.as_ref().unwrap();
                context.observe("racing", work)?;
                context.request_yield();
            }
            return Err(changed("renamed during scan"));
        }
        if self.begun {
            let context = self.context.as_ref().unwrap();
            assert_eq!(context.observed_work()?, work);
            assert!(context.is_yield_requested());
        }
        Ok(Manifest::from([(path(), entry())]))
    }
    fn read(&mut self, _: &RelativePath, _: &Entry, output: &mut dyn Write) -> io::Result<()> {
        self.reads += 1;
        output.write_all(&[3; 1024])?;
        Err(changed("truncated during read"))
    }
    fn apply(
        &mut self,
        _: &RelativePath,
        _: Option<&Entry>,
        desired: &Entry,
        input: &mut dyn Read,
    ) -> io::Result<Entry> {
        self.applies += 1;
        if self.applies == 1 {
            return Err(changed("destination was replaced"));
        }
        assert_eq!(io::copy(input, &mut io::sink())?, 256 * 1024);
        Ok(desired.clone())
    }
    fn remove(&mut self, _: &RelativePath, _: &Entry) -> io::Result<()> {
        Ok(())
    }
}
fn session() -> (
    RemoteEndpoint<UnixStream>,
    std::thread::JoinHandle<io::Result<()>>,
) {
    let (client, server) = UnixStream::pair().unwrap();
    let task = std::thread::spawn(move || {
        serve_with_timeout(
            server,
            Limits::default(),
            |_, _| {
                Ok(Box::new(Racing {
                    scans: 0,
                    reads: 0,
                    applies: 0,
                    context: None,
                    begun: false,
                }))
            },
            |_| Ok(false),
            socket_timeout,
        )
    });
    (
        RemoteEndpoint::connect_with_timeout(
            client,
            "mount".into(),
            7,
            Limits::default(),
            socket_timeout,
        )
        .unwrap(),
        task,
    )
}
#[test]
fn changed_scan_is_complete_failure_and_next_request_remains_aligned() {
    let (mut remote, task) = session();
    assert!(is_changed(&remote.scan().unwrap_err()));
    assert_eq!(remote.scan().unwrap().len(), 1);
    assert!(remote.is_dirty().unwrap());
    drop(remote);
    assert!(task.join().unwrap().is_err());
}
#[test]
fn rejected_apply_drains_only_its_payload_before_next_request() {
    let (mut remote, task) = session();
    let desired = entry();
    assert!(is_changed(
        &remote
            .apply(&path(), None, &desired, &mut vec![3; 256 * 1024].as_slice())
            .unwrap_err()
    ));
    assert_eq!(
        remote
            .apply(&path(), None, &desired, &mut vec![3; 256 * 1024].as_slice())
            .unwrap(),
        desired
    );
    assert!(remote.is_dirty().unwrap());
    drop(remote);
    assert!(task.join().unwrap().is_err());
}
#[test]
fn partial_read_ends_with_changed_and_next_request_remains_aligned() {
    let (mut remote, task) = session();
    let mut output = Vec::new();
    assert!(is_changed(
        &remote.read(&path(), &entry(), &mut output).unwrap_err()
    ));
    assert_eq!(output.len(), 1024);
    assert!(remote.is_dirty().unwrap());
    drop(remote);
    assert!(task.join().unwrap().is_err());
}
struct FailingOutput;
impl Write for FailingOutput {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::Error::other("destination full"))
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
#[test]
fn local_output_error_poisoned_stream_cannot_send_a_second_request() {
    let (mut remote, task) = session();
    assert!(remote.read(&path(), &entry(), &mut FailingOutput).is_err());
    assert!(remote.scan().unwrap_err().to_string().contains("poisoned"));
    drop(remote);
    assert!(task.join().unwrap().is_err());
}

#[test]
fn changed_reply_keeps_the_begun_pass_credit_and_yield_through_retry_and_report() {
    let (mut remote, task) = session();
    let ticket = remote
        .begin_sync(SyncOperation {
            run_token: "11111111-1111-4111-8111-111111111111".into(),
            binding_generation: 1,
            operation_id: "22222222-2222-4222-8222-222222222222".into(),
        })
        .unwrap();
    assert!(is_changed(&remote.scan().unwrap_err()));
    assert!(remote.is_dirty().unwrap());
    assert_eq!(remote.scan().unwrap().len(), 1);
    remote.report_committed(&ticket, 1).unwrap();
    drop(remote);
    assert!(task.join().unwrap().is_err());
}
