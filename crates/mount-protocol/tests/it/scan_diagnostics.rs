use firemage_mount_protocol::{
    MAX_CONTROL, PREVIOUS_VERSION, RemoteEndpoint, Request, Response, serve,
};
use firemage_mount_sync::{Endpoint, ObservedWork, OperationContext};
use firemage_mount_types::{
    Entry, Limits, Manifest, RelativePath, ScanIssue, ScanIssueCode, SyncActivity,
};
use std::{
    io::{self, Read, Write},
    os::unix::net::UnixStream,
};

struct DiagnosticEndpoint {
    skipped: Vec<RelativePath>,
    issues: Vec<ScanIssue>,
}
impl DiagnosticEndpoint {
    fn new() -> Self {
        let path = RelativePath::new(b"busy".to_vec()).unwrap();
        Self {
            skipped: vec![path.clone()],
            issues: vec![ScanIssue {
                path,
                code: ScanIssueCode::Changed,
                message: "File changed while reading".into(),
            }],
        }
    }
}
impl Endpoint for DiagnosticEndpoint {
    fn scan(&mut self) -> io::Result<Manifest> {
        Ok(Manifest::default())
    }
    fn skipped(&self) -> &[RelativePath] {
        &self.skipped
    }
    fn deferred_paths(&self) -> &[RelativePath] {
        &self.skipped
    }
    fn scan_issues(&self) -> &[ScanIssue] {
        &self.issues
    }
    fn scan_with_activity(
        &mut self,
        _: bool,
        report: &mut dyn FnMut(ObservedWork, SyncActivity) -> io::Result<()>,
    ) -> io::Result<Manifest> {
        report(
            ObservedWork {
                entries: 2,
                bytes: 64,
            },
            SyncActivity {
                entries_scanned: 2,
                bytes_hashed: 64,
                metrics: firemage_mount_types::SyncMetrics {
                    destination_batch_operations: 2,
                    destination_batch_parent_flushes: 1,
                    ..Default::default()
                },
                ..Default::default()
            },
        )?;
        self.scan()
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
#[test]
fn current_protocol_relays_measured_activity_and_issues_separately_from_protection() {
    let (client, server) = UnixStream::pair().unwrap();
    let thread = std::thread::spawn(move || {
        serve(
            server,
            Limits::default(),
            |_, _| Ok(Box::new(DiagnosticEndpoint::new())),
            |_| Ok(false),
        )
    });
    let mut endpoint =
        RemoteEndpoint::connect(client, "attachment".into(), 7, Limits::default()).unwrap();
    let context = OperationContext::new(&Limits::default(), None).unwrap();
    endpoint.set_operation_context(Some(context.clone()));
    assert!(endpoint.scan().unwrap().is_empty());
    assert_eq!(endpoint.skipped().len(), 1);
    assert_eq!(endpoint.deferred_paths(), endpoint.skipped());
    assert_eq!(endpoint.scan_issues().len(), 1);
    let activity = context.activity().unwrap();
    assert_eq!(activity.entries_scanned, 2);
    assert_eq!(activity.bytes_hashed, 64);
    drop(endpoint);
    assert!(thread.join().unwrap().is_err());
}
fn send(stream: &mut UnixStream, id: u64, request: &Request) {
    let bytes = serde_json::to_vec(request).unwrap();
    stream.write_all(&[0]).unwrap();
    stream.write_all(&id.to_be_bytes()).unwrap();
    stream.write_all(&7u64.to_be_bytes()).unwrap();
    stream
        .write_all(&(bytes.len() as u32).to_be_bytes())
        .unwrap();
    stream.write_all(&bytes).unwrap();
}
fn receive(stream: &mut UnixStream) -> Response {
    let mut header = [0u8; 21];
    stream.read_exact(&mut header).unwrap();
    let length = u32::from_be_bytes(header[17..21].try_into().unwrap()) as usize;
    assert!(length <= MAX_CONTROL);
    let mut bytes = vec![0; length];
    stream.read_exact(&mut bytes).unwrap();
    serde_json::from_slice(&bytes).unwrap()
}
#[test]
fn version_two_peer_never_receives_new_diagnostic_frames() {
    let (mut client, server) = UnixStream::pair().unwrap();
    let thread = std::thread::spawn(move || {
        serve(
            server,
            Limits::default(),
            |_, _| Ok(Box::new(DiagnosticEndpoint::new())),
            |_| Ok(false),
        )
    });
    send(
        &mut client,
        0,
        &Request::Hello {
            ordered_ignores: false,
            version: PREVIOUS_VERSION,
            epoch: 7,
            attachment_id: "old-client".into(),
            max_frame_bytes: MAX_CONTROL,
        },
    );
    assert!(matches!(
        receive(&mut client),
        Response::Hello {
            version: PREVIOUS_VERSION,
            ..
        }
    ));
    send(&mut client, 1, &Request::Scan);
    assert!(matches!(receive(&mut client), Response::Work { .. }));
    assert!(matches!(receive(&mut client), Response::Skipped { .. }));
    assert!(matches!(receive(&mut client), Response::Done));
    drop(client);
    assert!(thread.join().unwrap().is_err());
}

#[test]
fn deferred_paths_survive_the_display_issue_cap() {
    let (client, server) = UnixStream::pair().unwrap();
    let thread = std::thread::spawn(move || {
        let mut endpoint = DiagnosticEndpoint::new();
        endpoint.skipped = (0..80)
            .map(|index| RelativePath::new(format!("busy-{index}").into_bytes()).unwrap())
            .collect();
        endpoint.issues = endpoint
            .skipped
            .iter()
            .take(64)
            .map(|path| ScanIssue {
                path: path.clone(),
                code: ScanIssueCode::Changed,
                message: "Changing file".into(),
            })
            .collect();
        serve(
            server,
            Limits::default(),
            |_, _| Ok(Box::new(endpoint)),
            |_| Ok(false),
        )
    });
    let mut endpoint =
        RemoteEndpoint::connect(client, "attachment".into(), 7, Limits::default()).unwrap();
    endpoint.scan().unwrap();
    assert_eq!(endpoint.scan_issues().len(), 64);
    assert_eq!(endpoint.deferred_paths().len(), 80);
    assert_eq!(endpoint.deferred_paths(), endpoint.skipped());
    drop(endpoint);
    assert!(thread.join().unwrap().is_err());
}

fn consume_request(stream: &mut UnixStream) {
    let mut header = [0; 21];
    stream.read_exact(&mut header).unwrap();
    let length = u32::from_be_bytes(header[17..21].try_into().unwrap()) as usize;
    assert!(length <= MAX_CONTROL);
    let mut body = vec![0; length];
    stream.read_exact(&mut body).unwrap();
    serde_json::from_slice::<Request>(&body).unwrap();
}
fn respond(stream: &mut UnixStream, id: u64, response: &Response) {
    let body = serde_json::to_vec(response).unwrap();
    stream.write_all(&[0]).unwrap();
    stream.write_all(&id.to_be_bytes()).unwrap();
    stream.write_all(&7u64.to_be_bytes()).unwrap();
    stream
        .write_all(&(body.len() as u32).to_be_bytes())
        .unwrap();
    stream.write_all(&body).unwrap();
}

#[test]
fn malformed_deferred_paths_poison_the_remote_session() {
    for names in [vec!["missing"], vec!["a", "a"], vec!["a", "b", "c"]] {
        let (client, mut server) = UnixStream::pair().unwrap();
        let thread = std::thread::spawn(move || {
            consume_request(&mut server);
            respond(
                &mut server,
                0,
                &Response::Hello {
                    ordered_ignores: false,
                    version: firemage_mount_protocol::VERSION,
                    epoch: 7,
                    max_frame_bytes: MAX_CONTROL,
                    identity: None,
                },
            );
            consume_request(&mut server);
            for name in ["a", "b"] {
                respond(
                    &mut server,
                    1,
                    &Response::Skipped {
                        path: RelativePath::new(name.as_bytes()).unwrap(),
                    },
                );
            }
            for name in names {
                respond(
                    &mut server,
                    1,
                    &Response::Deferred {
                        path: RelativePath::new(name.as_bytes()).unwrap(),
                    },
                );
            }
            respond(&mut server, 1, &Response::Done);
        });
        let limits = Limits {
            max_entries: 2,
            ..Limits::default()
        };
        let mut endpoint = RemoteEndpoint::connect(client, "attachment".into(), 7, limits).unwrap();
        assert!(endpoint.scan().is_err());
        assert!(endpoint.is_dirty().is_err());
        thread.join().unwrap();
    }
}

#[test]
fn version_three_keeps_diagnostics_and_omits_new_local_metrics() {
    let (mut client, server) = UnixStream::pair().unwrap();
    let thread = std::thread::spawn(move || {
        serve(
            server,
            Limits::default(),
            |_, _| Ok(Box::new(DiagnosticEndpoint::new())),
            |_| Ok(false),
        )
    });
    send(
        &mut client,
        0,
        &Request::Hello {
            ordered_ignores: false,
            version: firemage_mount_protocol::DIAGNOSTIC_VERSION,
            epoch: 7,
            attachment_id: "v3".into(),
            max_frame_bytes: MAX_CONTROL,
        },
    );
    assert!(matches!(
        receive(&mut client),
        Response::Hello {
            version: firemage_mount_protocol::DIAGNOSTIC_VERSION,
            ..
        }
    ));
    send(&mut client, 1, &Request::Scan);
    assert!(matches!(receive(&mut client), Response::Work { .. }));
    let Response::Activity { activity } = receive(&mut client) else {
        panic!("v3 lost activity");
    };
    assert!(activity.metrics.is_empty());
    assert!(
        serde_json::to_value(activity)
            .unwrap()
            .get("metrics")
            .is_none()
    );
    assert!(matches!(receive(&mut client), Response::Skipped { .. }));
    assert!(matches!(receive(&mut client), Response::Deferred { .. }));
    assert!(matches!(receive(&mut client), Response::ScanIssue { .. }));
    assert!(matches!(receive(&mut client), Response::Done));
    drop(client);
    assert!(thread.join().unwrap().is_err());
}
