use firemage_mount_fs::FilesystemEndpoint;
use firemage_mount_protocol::{RemoteEndpoint, Response, serve_with_timeout, socket_timeout};
use firemage_mount_sync::Coordinator;
use firemage_mount_types::{ConflictPolicy, Direction, Limits, Permissions};
use std::{
    io::{self, Read, Write},
    os::unix::net::UnixStream,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

struct LostTerminal {
    stream: UnixStream,
    dropped: Arc<AtomicBool>,
}
impl Read for LostTerminal {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        self.stream.read(bytes)
    }
}
impl Write for LostTerminal {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if matches!(
            serde_json::from_slice::<Response>(bytes),
            Ok(Response::BatchDone { .. })
        ) {
            self.dropped.store(true, Ordering::SeqCst);
            self.stream.shutdown(std::net::Shutdown::Both)?;
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "lost terminal batch ACK",
            ));
        }
        self.stream.write(bytes)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}
fn lost_timeout(stream: &LostTerminal, timeout: Option<Duration>) -> io::Result<()> {
    socket_timeout(&stream.stream, timeout)
}
fn filesystem(path: &Path) -> FilesystemEndpoint {
    FilesystemEndpoint::open(path, Limits::default(), Permissions::default()).unwrap()
}

#[test]
fn small_file_batch_lost_ack_reopens_and_reconciles_conflicts_instead_of_replaying() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source");
    let guest = root.path().join("guest");
    let state = root.path().join("state");
    std::fs::create_dir(&source).unwrap();
    std::fs::create_dir(&guest).unwrap();
    for index in 0..4 {
        std::fs::write(
            source.join(format!("file-{index}")),
            vec![index as u8; 4096],
        )
        .unwrap();
    }
    let dropped = Arc::new(AtomicBool::new(false));
    let observed = dropped.clone();
    let (client, server) = UnixStream::pair().unwrap();
    let destination = filesystem(&guest);
    let first = std::thread::spawn(move || {
        serve_with_timeout(
            LostTerminal {
                stream: server,
                dropped: observed,
            },
            Limits::default(),
            |_, _| Ok(Box::new(destination)),
            |_| Ok(false),
            lost_timeout,
        )
    });
    let mut remote = RemoteEndpoint::connect_with_timeout(
        client,
        "vm".into(),
        7,
        Limits::default(),
        socket_timeout,
    )
    .unwrap();
    let mut source_endpoint = filesystem(&source);
    let mut coordinator =
        Coordinator::open(&state, Limits::default(), ConflictPolicy::VmWins).unwrap();
    assert!(
        coordinator
            .synchronize(
                "vm",
                &mut source_endpoint,
                &mut remote,
                Direction::Bidirectional
            )
            .is_err()
    );
    assert!(
        dropped.load(Ordering::SeqCst),
        "the recovery fixture must reach a real batch terminal ACK"
    );
    drop(remote);
    drop(coordinator);
    assert!(first.join().unwrap().is_err());
    for index in 0..4 {
        assert_eq!(
            std::fs::read(guest.join(format!("file-{index}"))).unwrap(),
            vec![index as u8; 4096]
        );
    }
    std::fs::write(source.join("file-0"), b"host edit after lost ACK").unwrap();
    std::fs::write(guest.join("file-0"), b"guest edit after lost ACK").unwrap();
    let destination = filesystem(&guest);
    let (client, server) = UnixStream::pair().unwrap();
    let second = std::thread::spawn(move || {
        serve_with_timeout(
            server,
            Limits::default(),
            |_, _| Ok(Box::new(destination)),
            |_| Ok(false),
            socket_timeout,
        )
    });
    let mut remote = RemoteEndpoint::connect_with_timeout(
        client,
        "vm".into(),
        8,
        Limits::default(),
        socket_timeout,
    )
    .unwrap();
    let mut coordinator =
        Coordinator::open(&state, Limits::default(), ConflictPolicy::VmWins).unwrap();
    coordinator
        .synchronize(
            "vm",
            &mut source_endpoint,
            &mut remote,
            Direction::Bidirectional,
        )
        .unwrap();
    assert_eq!(
        std::fs::read(source.join("file-0")).unwrap(),
        b"guest edit after lost ACK"
    );
    assert_eq!(
        std::fs::read(guest.join("file-0")).unwrap(),
        b"guest edit after lost ACK"
    );
    drop(remote);
    assert!(second.join().unwrap().is_err());
}
