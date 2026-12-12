use firemage_mount_protocol::{RemoteEndpoint, serve};
use firemage_mount_sync::Endpoint;
use firemage_mount_types::{Entry, Limits, Manifest, RelativePath};
use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
struct Empty;
impl Endpoint for Empty {
    fn scan(&mut self) -> io::Result<Manifest> {
        Ok(Manifest::new())
    }
    fn read(&mut self, _: &RelativePath, _: &Entry, _: &mut dyn Write) -> io::Result<()> {
        unreachable!()
    }
    fn apply(
        &mut self,
        _: &RelativePath,
        _: Option<&Entry>,
        desired: &Entry,
        input: &mut dyn Read,
    ) -> io::Result<Entry> {
        io::copy(input, &mut io::sink())?;
        let mut forged = desired.clone();
        forged.kind = firemage_mount_types::EntryKind::Directory;
        Ok(forged)
    }
    fn remove(&mut self, _: &RelativePath, _: &Entry) -> io::Result<()> {
        unreachable!()
    }
}
#[test]
fn binds_session_and_streams_complete_empty_scan() {
    let (client, server) = UnixStream::pair().unwrap();
    let thread = std::thread::spawn(move || {
        serve(
            server,
            Limits::default(),
            |id, epoch| {
                assert_eq!(id, "mount");
                assert_eq!(epoch, 7);
                Ok(Box::new(Empty))
            },
            |_| Ok(false),
        )
    });
    let mut remote = RemoteEndpoint::connect(client, "mount".into(), 7, Limits::default()).unwrap();
    assert!(remote.scan().unwrap().is_empty());
    drop(remote);
    assert!(thread.join().unwrap().is_err());
}
/// Reports its paths as skipped, or fails every scan when it has none.
struct Skipping(Vec<RelativePath>);
impl Endpoint for Skipping {
    fn scan(&mut self) -> io::Result<Manifest> {
        if self.0.is_empty() {
            return Err(io::Error::other("dir/x: file changed during mount scan"));
        }
        Ok(Manifest::new())
    }
    fn skipped(&self) -> &[RelativePath] {
        &self.0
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
fn session(
    endpoint: Skipping,
) -> (
    RemoteEndpoint<UnixStream>,
    std::thread::JoinHandle<io::Result<()>>,
) {
    let (client, server) = UnixStream::pair().unwrap();
    let thread = std::thread::spawn(move || {
        serve(
            server,
            Limits::default(),
            |_, _| Ok(Box::new(endpoint)),
            |_| Ok(false),
        )
    });
    let remote = RemoteEndpoint::connect(client, "mount".into(), 7, Limits::default()).unwrap();
    (remote, thread)
}
#[test]
fn scans_carry_skipped_paths() {
    let socket = RelativePath::new(b"agent.sock".to_vec()).unwrap();
    let (mut remote, thread) = session(Skipping(vec![socket.clone()]));
    assert!(remote.scan().unwrap().is_empty());
    assert_eq!(remote.skipped(), [socket]);
    drop(remote);
    assert!(thread.join().unwrap().is_err());
}
#[test]
fn failed_scans_report_their_reason() {
    let (mut remote, thread) = session(Skipping(Vec::new()));
    let error = remote.scan().unwrap_err();
    assert_eq!(error.to_string(), "dir/x: file changed during mount scan");
    assert!(thread.join().unwrap().is_err());
}
#[test]
fn oversized_frame_is_rejected_before_payload_read() {
    let (client, server) = UnixStream::pair().unwrap();
    let thread = std::thread::spawn(move || {
        serve(
            server,
            Limits::default(),
            |_, _| Ok(Box::new(Empty)),
            |_| Ok(false),
        )
    });
    let mut client = client;
    let mut header = [0u8; 21];
    header[17..21].copy_from_slice(&u32::MAX.to_be_bytes());
    client.write_all(&header).unwrap();
    assert!(thread.join().unwrap().is_err());
}

#[test]
fn negotiated_frame_cap_rejects_large_header_before_payload() {
    let (client, server) = UnixStream::pair().unwrap();
    let thread = std::thread::spawn(move || {
        serve(
            server,
            Limits::default(),
            |_, _| Ok(Box::new(Empty)),
            |_| Ok(false),
        )
    });
    let limits = Limits {
        max_frame_bytes: 4096,
        ..Limits::default()
    };
    let remote = RemoteEndpoint::connect(client, "mount".into(), 7, limits).unwrap();
    let mut stream = remote.into_inner();
    let mut header = [0u8; 21];
    header[1..9].copy_from_slice(&1u64.to_be_bytes());
    header[9..17].copy_from_slice(&7u64.to_be_bytes());
    header[17..21].copy_from_slice(&4097u32.to_be_bytes());
    stream.write_all(&header).unwrap();
    assert!(thread.join().unwrap().is_err());
}

#[test]
fn apply_acknowledgment_cannot_substitute_untransferred_content() {
    let (client, server) = UnixStream::pair().unwrap();
    let thread = std::thread::spawn(move || {
        serve(
            server,
            Limits::default(),
            |_, _| Ok(Box::new(Empty)),
            |_| Ok(false),
        )
    });
    let mut remote = RemoteEndpoint::connect(client, "mount".into(), 7, Limits::default()).unwrap();
    let desired = Entry {
        kind: firemage_mount_types::EntryKind::File {
            size: 0,
            digest: [0; 32],
        },
        mode: 0o600,
        xattrs: Default::default(),
        hardlink: None,
        modified_ns: None,
    };
    let error = remote
        .apply(
            &RelativePath::new(b"file".to_vec()).unwrap(),
            None,
            &desired,
            &mut io::empty(),
        )
        .unwrap_err();
    assert!(error.to_string().contains("acknowledgment changed content"));
    drop(remote);
    assert!(thread.join().unwrap().is_err());
}
