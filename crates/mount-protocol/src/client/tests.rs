use super::*;
use firemage_mount_sync::Endpoint;
use std::{
    os::unix::net::UnixStream,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

fn peer(
    reply: impl FnOnce(&mut UnixStream) + Send + 'static,
) -> (RemoteEndpoint<UnixStream>, std::thread::JoinHandle<()>) {
    let (client, mut server) = UnixStream::pair().unwrap();
    server
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    server
        .set_write_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let task = std::thread::spawn(move || {
        let _: Request = receive(&mut server, 0, 7, MAX_CONTROL).unwrap();
        send(
            &mut server,
            0,
            7,
            &Response::Hello {
                ordered_ignores: false,
                version: VERSION,
                epoch: 7,
                max_frame_bytes: MAX_CONTROL,
                identity: None,
            },
            MAX_CONTROL,
        )
        .unwrap();
        let _: Request = receive(&mut server, 1, 7, MAX_CONTROL).unwrap();
        reply(&mut server);
    });
    (
        RemoteEndpoint::connect_with_timeout(
            client,
            "binding".into(),
            7,
            Limits::default(),
            socket_timeout,
        )
        .unwrap(),
        task,
    )
}

#[test]
fn complete_peer_rejection_and_malformed_frame_remain_terminal_on_later_calls() {
    for malformed in [false, true] {
        let (mut remote, task) = peer(move |server| {
            if malformed {
                server.write_all(&[9; 21]).unwrap();
            } else {
                send(
                    server,
                    1,
                    7,
                    &Response::Failure {
                        code: FailureCode::Failed,
                        message: "invalid binding generation".into(),
                    },
                    MAX_CONTROL,
                )
                .unwrap();
            }
        });
        assert_eq!(remote.scan().unwrap_err().kind(), io::ErrorKind::Other);
        assert!(!remote.is_reconnect_required());
        assert_eq!(remote.scan().unwrap_err().kind(), io::ErrorKind::Other);
        assert!(!remote.is_reconnect_required());
        task.join().unwrap();
    }
}

#[test]
fn actual_peer_eof_requires_reconnect_on_first_and_later_calls() {
    let (mut remote, task) = peer(|_| {});
    assert_eq!(
        remote.scan().unwrap_err().kind(),
        io::ErrorKind::UnexpectedEof
    );
    assert!(remote.is_reconnect_required());
    assert_eq!(
        remote.scan().unwrap_err().kind(),
        io::ErrorKind::NotConnected
    );
    task.join().unwrap();
}

struct LocalOutput(io::ErrorKind);
impl Write for LocalOutput {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::Error::new(self.0, "local output rejected"))
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
#[test]
fn local_payload_error_cannot_inherit_transport_error_kind() {
    use firemage_mount_types::{Entry, EntryKind};
    for kind in [
        io::ErrorKind::NotConnected,
        io::ErrorKind::BrokenPipe,
        io::ErrorKind::TimedOut,
    ] {
        let entry = Entry {
            kind: EntryKind::File {
                size: 1,
                digest: [1; 32],
            },
            mode: 0o644,
            xattrs: Default::default(),
            hardlink: None,
            modified_ns: None,
        };
        let (mut remote, task) = peer(|server| {
            write_frame(server, 1, 7, Frame::Chunk(vec![1]), MAX_CONTROL).unwrap();
            write_frame(server, 1, 7, Frame::End, MAX_CONTROL).unwrap();
        });
        let path = RelativePath::new(b"file".to_vec()).unwrap();
        assert_eq!(
            remote
                .read(&path, &entry, &mut LocalOutput(kind))
                .unwrap_err()
                .kind(),
            kind
        );
        assert!(!remote.is_reconnect_required());
        assert_eq!(remote.scan().unwrap_err().kind(), io::ErrorKind::Other);
        task.join().unwrap();
    }
}

#[test]
fn canceled_transport_retains_typed_cause_without_sending_another_request() {
    struct Writes {
        input: io::Cursor<Vec<u8>>,
        count: Arc<AtomicUsize>,
    }
    impl Read for Writes {
        fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
            self.input.read(bytes)
        }
    }
    impl Write for Writes {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.count.fetch_add(bytes.len(), Ordering::AcqRel);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut hello = Vec::new();
    send(
        &mut hello,
        0,
        7,
        &Response::Hello {
            ordered_ignores: false,
            version: VERSION,
            epoch: 7,
            max_frame_bytes: MAX_CONTROL,
            identity: None,
        },
        MAX_CONTROL,
    )
    .unwrap();
    let count = Arc::new(AtomicUsize::new(0));
    let mut remote = RemoteEndpoint::connect(
        Writes {
            input: io::Cursor::new(hello),
            count: count.clone(),
        },
        "binding".into(),
        7,
        Limits::default(),
    )
    .unwrap();
    let context = OperationContext::new(&Limits::default(), None).unwrap();
    context.cancel();
    remote.set_operation_context(Some(context));
    let written = count.load(Ordering::Acquire);
    for _ in 0..2 {
        let error = remote.scan().unwrap_err();
        assert_eq!(
            firemage_mount_sync::work_interruption_kind(&error),
            Some(firemage_mount_sync::WorkInterruption::Canceled)
        );
        assert_eq!(error.kind(), io::ErrorKind::NotConnected);
        assert!(remote.is_reconnect_required());
        assert_eq!(count.load(Ordering::Acquire), written);
    }
}

struct CancelTransfer {
    context: OperationContext,
    cancel: bool,
}
impl Write for CancelTransfer {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        if self.cancel {
            self.context.cancel();
        }
        Err(firemage_mount_sync::work_interruption(
            firemage_mount_sync::WorkInterruption::Canceled,
        ))
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
impl Read for CancelTransfer {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        if self.cancel {
            self.context.cancel();
        }
        Err(firemage_mount_sync::work_interruption(
            firemage_mount_sync::WorkInterruption::Canceled,
        ))
    }
}
#[test]
fn transfer_interruption_requires_its_own_canceled_context() {
    use firemage_mount_types::{Entry, EntryKind};
    for cancel in [false, true] {
        for apply in [false, true] {
            let entry = Entry {
                kind: EntryKind::File {
                    size: 1,
                    digest: [1; 32],
                },
                mode: 0o644,
                xattrs: Default::default(),
                hardlink: None,
                modified_ns: None,
            };
            let (mut remote, task) = peer(move |server| {
                if !apply {
                    write_frame(server, 1, 7, Frame::Chunk(vec![1]), MAX_CONTROL).unwrap();
                }
            });
            let context = OperationContext::new(&Limits::default(), None).unwrap();
            remote.set_operation_context(Some(context.clone()));
            let mut transfer = CancelTransfer { context, cancel };
            let path = RelativePath::new(b"file".to_vec()).unwrap();
            let error = if apply {
                remote
                    .apply(&path, None, &entry, &mut transfer)
                    .unwrap_err()
            } else {
                remote.read(&path, &entry, &mut transfer).unwrap_err()
            };
            assert_eq!(remote.is_reconnect_required(), cancel);
            assert_eq!(
                firemage_mount_sync::work_interruption_kind(&error),
                Some(firemage_mount_sync::WorkInterruption::Canceled)
            );
            assert_eq!(
                remote.scan().unwrap_err().kind(),
                if cancel {
                    io::ErrorKind::NotConnected
                } else {
                    io::ErrorKind::Other
                }
            );
            task.join().unwrap();
        }
    }
}

#[test]
fn observation_after_an_actual_request_marks_owned_cancellation() {
    use firemage_mount_types::{Entry, EntryKind};
    for apply in [false, true] {
        let entry = Entry {
            kind: EntryKind::File {
                size: 1,
                digest: [1; 32],
            },
            mode: 0o644,
            xattrs: Default::default(),
            hardlink: None,
            modified_ns: None,
        };
        let (mut remote, task) = peer(|_| {});
        let context = OperationContext::new(&Limits::default(), None).unwrap();
        remote.set_operation_context(Some(context.clone()));
        let path = RelativePath::new(b"file".to_vec()).unwrap();
        remote
            .request(if apply {
                Request::Apply {
                    path: path.clone(),
                    expected: None,
                    desired: entry.clone(),
                }
            } else {
                Request::Read {
                    path: path.clone(),
                    expected: entry.clone(),
                }
            })
            .unwrap();
        context.cancel();
        assert_eq!(
            remote
                .observe_transfer(if apply { "apply" } else { "read" }, &path, &entry)
                .unwrap_err()
                .kind(),
            io::ErrorKind::NotConnected
        );
        assert!(remote.is_reconnect_required());
        assert_eq!(
            remote.scan().unwrap_err().kind(),
            io::ErrorKind::NotConnected
        );
        task.join().unwrap();
    }
}
