use firemage_mount_fs::FilesystemEndpoint;
use firemage_mount_sync::{Coordinator, Endpoint};
use firemage_mount_types::{
    ConflictPolicy, Direction, Entry, Limits, Manifest, Permissions, RelativePath,
};
use std::io::{self, Read, Write};

fn endpoint(path: &std::path::Path, limits: Limits) -> FilesystemEndpoint {
    FilesystemEndpoint::open(path, limits, Permissions::default()).unwrap()
}
struct FailSecond {
    inner: FilesystemEndpoint,
    writes: usize,
}
impl Endpoint for FailSecond {
    fn scan(&mut self) -> io::Result<Manifest> {
        self.inner.scan()
    }
    fn read(&mut self, p: &RelativePath, e: &Entry, w: &mut dyn Write) -> io::Result<()> {
        self.inner.read(p, e, w)
    }
    fn apply(
        &mut self,
        p: &RelativePath,
        e: Option<&Entry>,
        d: &Entry,
        r: &mut dyn Read,
    ) -> io::Result<Entry> {
        self.writes += 1;
        if self.writes == 2 {
            return Err(io::Error::other("injected crash before second write"));
        }
        self.inner.apply(p, e, d, r)
    }
    fn remove(&mut self, p: &RelativePath, e: &Entry) -> io::Result<()> {
        self.inner.remove(p, e)
    }
}
#[test]
fn multiple_new_files_survive_capture_gc() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source");
    let guest = root.path().join("guest");
    std::fs::create_dir(&source).unwrap();
    std::fs::create_dir(&guest).unwrap();
    for name in ["one", "two", "three"] {
        std::fs::write(source.join(name), name).unwrap();
    }
    let mut s = endpoint(&source, Limits::default());
    let mut g = endpoint(&guest, Limits::default());
    let mut c = Coordinator::open(
        &root.path().join("state"),
        Limits::default(),
        ConflictPolicy::HostWins,
    )
    .unwrap();
    c.synchronize("vm", &mut s, &mut g, Direction::Bidirectional)
        .unwrap();
    for name in ["one", "two", "three"] {
        assert_eq!(std::fs::read(guest.join(name)).unwrap(), name.as_bytes());
    }
}
#[test]
fn interrupted_transaction_rescans_instead_of_replaying_stale_writes() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source");
    let guest = root.path().join("guest");
    let state = root.path().join("state");
    std::fs::create_dir(&source).unwrap();
    std::fs::create_dir(&guest).unwrap();
    for directory in [&source, &guest] {
        for name in ["a", "b"] {
            std::fs::write(directory.join(name), b"old").unwrap();
        }
    }
    let mut s = endpoint(&source, Limits::default());
    let mut g = endpoint(&guest, Limits::default());
    let mut c = Coordinator::open(&state, Limits::default(), ConflictPolicy::HostWins).unwrap();
    c.synchronize("vm", &mut s, &mut g, Direction::Bidirectional)
        .unwrap();
    std::fs::write(guest.join("a"), b"guest-a").unwrap();
    std::fs::write(guest.join("b"), b"guest-b").unwrap();
    let mut failing = FailSecond {
        inner: s,
        writes: 0,
    };
    assert!(
        c.synchronize("vm", &mut failing, &mut g, Direction::Bidirectional)
            .is_err()
    );
    drop(c);
    std::fs::write(source.join("a"), b"outside-change").unwrap();
    let mut c = Coordinator::open(&state, Limits::default(), ConflictPolicy::HostWins).unwrap();
    let mut s = endpoint(&source, Limits::default());
    c.synchronize("vm", &mut s, &mut g, Direction::Bidirectional)
        .unwrap();
    assert_eq!(std::fs::read(guest.join("a")).unwrap(), b"outside-change");
    assert_eq!(std::fs::read(source.join("b")).unwrap(), b"guest-b");
}
