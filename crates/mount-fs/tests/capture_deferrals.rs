use firemage_mount_fs::FilesystemEndpoint;
use firemage_mount_sync::{Coordinator, Endpoint, OperationContext};
use firemage_mount_types::{
    ConflictPolicy, Direction, Entry, Limits, Manifest, Permissions, RelativePath,
};
use std::{
    fs,
    io::{self, Read, Write},
    os::unix::fs::MetadataExt,
};
struct HotSource {
    inner: FilesystemEndpoint,
    hot: bool,
}
impl Endpoint for HotSource {
    fn set_operation_context(&mut self, context: Option<OperationContext>) {
        self.inner.set_operation_context(context);
    }
    fn scan(&mut self) -> io::Result<Manifest> {
        self.inner.scan()
    }
    fn read(
        &mut self,
        path: &RelativePath,
        entry: &Entry,
        output: &mut dyn Write,
    ) -> io::Result<()> {
        if self.hot && (path.as_bytes() == b"a" || path.as_bytes().starts_with(b"a/")) {
            return Err(firemage_mount_sync::changed("file changed during capture"));
        }
        self.inner.read(path, entry, output)
    }
    fn apply(
        &mut self,
        path: &RelativePath,
        expected: Option<&Entry>,
        desired: &Entry,
        input: &mut dyn Read,
    ) -> io::Result<Entry> {
        self.inner.apply(path, expected, desired, input)
    }
    fn remove(&mut self, path: &RelativePath, expected: &Entry) -> io::Result<()> {
        self.inner.remove(path, expected)
    }
}

#[test]
fn deferred_baseline_growth_is_rejected_before_effects_and_remains_reopenable() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source");
    let guest = root.path().join("guest");
    fs::create_dir_all(source.join("a")).unwrap();
    fs::create_dir(&guest).unwrap();
    fs::write(source.join("a/first"), b"old").unwrap();
    fs::write(source.join("a/second"), b"old").unwrap();
    fs::write(source.join("stable"), b"stable").unwrap();
    let limits = Limits {
        max_entries: 5,
        ..Limits::default()
    };
    let mut s = HotSource {
        inner: FilesystemEndpoint::open(&source, limits.clone(), Permissions::default()).unwrap(),
        hot: false,
    };
    let mut g = FilesystemEndpoint::open(&guest, limits.clone(), Permissions::default()).unwrap();
    let state = root.path().join("state");
    let mut coordinator =
        Coordinator::open(&state, limits.clone(), ConflictPolicy::HostWins).unwrap();
    coordinator
        .synchronize("vm", &mut s, &mut g, Direction::Bidirectional)
        .unwrap();
    fs::remove_file(source.join("a/second")).unwrap();
    fs::write(source.join("a/first"), b"new").unwrap();
    fs::write(source.join("new-one"), b"new one").unwrap();
    fs::write(source.join("new-two"), b"new two").unwrap();
    s.hot = true;
    let error = coordinator
        .synchronize("vm", &mut s, &mut g, Direction::Bidirectional)
        .unwrap_err();
    assert!(error.to_string().contains("entry limit"), "{error}");
    assert!(!guest.join("new-one").exists());
    assert!(!guest.join("new-two").exists());
    assert_eq!(fs::read(guest.join("a/first")).unwrap(), b"old");
    assert_eq!(fs::read(guest.join("a/second")).unwrap(), b"old");
    drop(coordinator);
    Coordinator::open(&state, limits, ConflictPolicy::HostWins).unwrap();
}
#[test]
fn capture_deferral_preserves_cross_root_hardlinks_and_resumes_after_change_stops() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source");
    let guest = root.path().join("guest");
    fs::create_dir(&source).unwrap();
    fs::create_dir(&guest).unwrap();
    fs::write(source.join("a"), b"old").unwrap();
    fs::hard_link(source.join("a"), source.join("link")).unwrap();
    fs::write(source.join("stable"), b"old stable").unwrap();
    let limits = Limits::default();
    let mut s = HotSource {
        inner: FilesystemEndpoint::open(&source, limits.clone(), Permissions::default()).unwrap(),
        hot: false,
    };
    let mut g = FilesystemEndpoint::open(&guest, limits.clone(), Permissions::default()).unwrap();
    let mut c =
        Coordinator::open(&root.path().join("state"), limits, ConflictPolicy::HostWins).unwrap();
    c.synchronize("vm", &mut s, &mut g, Direction::Bidirectional)
        .unwrap();
    fs::write(source.join("a"), b"new").unwrap();
    fs::write(source.join("stable"), b"new stable").unwrap();
    s.hot = true;
    c.synchronize("vm", &mut s, &mut g, Direction::Bidirectional)
        .unwrap();
    for file in ["a", "link"] {
        assert_eq!(fs::read(guest.join(file)).unwrap(), b"old");
    }
    assert_eq!(
        fs::metadata(guest.join("a")).unwrap().ino(),
        fs::metadata(guest.join("link")).unwrap().ino()
    );
    assert_eq!(fs::read(guest.join("stable")).unwrap(), b"new stable");
    assert!(!c.deferred_issues().is_empty());
    s.hot = false;
    c.synchronize("vm", &mut s, &mut g, Direction::Bidirectional)
        .unwrap();
    for file in ["a", "link"] {
        assert_eq!(fs::read(guest.join(file)).unwrap(), b"new");
    }
    assert_eq!(
        fs::metadata(guest.join("a")).unwrap().ino(),
        fs::metadata(guest.join("link")).unwrap().ino()
    );
}
