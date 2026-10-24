mod support;
use firemage_mount_sync::{Coordinator, Endpoint};
use firemage_mount_types::{ConflictPolicy, Direction, Entry, Limits, Manifest, RelativePath};
use std::io::{self, Read, Write};
use support::{Memory, path};

#[derive(Default)]
struct PartialScan {
    inner: Memory,
    skipped: Vec<RelativePath>,
    deferred: Vec<RelativePath>,
    failed_write: Option<RelativePath>,
}
impl PartialScan {
    fn defer(&mut self, name: &str) {
        self.skipped.push(path(name));
        self.deferred.push(path(name));
    }
    fn resume(&mut self) {
        self.skipped.clear();
        self.deferred.clear();
    }
}
impl Endpoint for PartialScan {
    fn tree_identity(&self) -> Option<&str> {
        self.inner.tree_identity()
    }
    fn skipped(&self) -> &[RelativePath] {
        &self.skipped
    }
    fn deferred_paths(&self) -> &[RelativePath] {
        &self.deferred
    }
    fn scan(&mut self) -> io::Result<Manifest> {
        let mut manifest = self.inner.scan()?;
        manifest.retain(|path, _| {
            !self
                .skipped
                .iter()
                .any(|root| path == root || path.is_descendant_of(root))
        });
        Ok(manifest)
    }
    fn read(
        &mut self,
        path: &RelativePath,
        expected: &Entry,
        output: &mut dyn Write,
    ) -> io::Result<()> {
        self.inner.read(path, expected, output)
    }
    fn apply(
        &mut self,
        path: &RelativePath,
        expected: Option<&Entry>,
        desired: &Entry,
        input: &mut dyn Read,
    ) -> io::Result<Entry> {
        if self.failed_write.as_ref() == Some(path) {
            return Err(io::Error::other("injected failure before the next write"));
        }
        self.inner.apply(path, expected, desired, input)
    }
    fn remove(&mut self, path: &RelativePath, expected: &Entry) -> io::Result<()> {
        self.inner.remove(path, expected)
    }
}
fn sync(c: &mut Coordinator, source: &mut dyn Endpoint, guest: &mut dyn Endpoint) {
    c.synchronize("vm", source, guest, Direction::Bidirectional)
        .unwrap();
}

#[test]
fn transient_scan_deferrals_preserve_one_sided_edits_after_reopen() {
    for defer_source in [true, false] {
        for healthy_change in [true, false] {
            let root = tempfile::tempdir().unwrap();
            let policy = if defer_source {
                ConflictPolicy::HostWins
            } else {
                ConflictPolicy::VmWins
            };
            let mut c = Coordinator::open(root.path(), Limits::default(), policy).unwrap();
            let mut source = PartialScan {
                inner: Memory::default().file("a", b"base"),
                ..Default::default()
            };
            let mut guest = PartialScan {
                inner: Memory::with_identity("guest"),
                ..Default::default()
            };
            sync(&mut c, &mut source, &mut guest);
            if defer_source {
                source.defer("a");
            } else {
                guest.defer("a");
            }
            if healthy_change {
                source.inner.write("healthy", b"new");
            }
            sync(&mut c, &mut source, &mut guest);
            if healthy_change {
                assert_eq!(guest.inner.content("healthy"), Some(b"new".as_slice()));
            }
            drop(c);
            let mut c = Coordinator::open(root.path(), Limits::default(), policy).unwrap();
            if defer_source {
                guest.inner.write("a", b"edit");
            } else {
                source.inner.write("a", b"edit");
            }
            source.resume();
            guest.resume();
            sync(&mut c, &mut source, &mut guest);
            assert_eq!(source.inner.content("a"), Some(b"edit".as_slice()));
            assert_eq!(guest.inner.content("a"), Some(b"edit".as_slice()));
        }
    }
}

#[test]
fn transient_scan_preserves_another_vms_accepted_origin() {
    for healthy_change in [true, false] {
        let root = tempfile::tempdir().unwrap();
        let mut c =
            Coordinator::open(root.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
        let mut source = PartialScan {
            inner: Memory::default().file("a", b"base"),
            ..Default::default()
        };
        let mut first = Memory::with_identity("first");
        let mut second = Memory::with_identity("second");
        sync(&mut c, &mut source, &mut second);
        c.synchronize("first", &mut source, &mut first, Direction::Bidirectional)
            .unwrap();
        first.write("a", b"first edit");
        c.synchronize("first", &mut source, &mut first, Direction::Bidirectional)
            .unwrap();
        source.defer("a");
        if healthy_change {
            source.inner.write("healthy", b"new");
        }
        sync(&mut c, &mut source, &mut second);
        drop(c);
        let mut c =
            Coordinator::open(root.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
        second.write("a", b"second edit");
        source.resume();
        sync(&mut c, &mut source, &mut second);
        assert_eq!(source.inner.content("a"), Some(b"second edit".as_slice()));
        assert_eq!(second.content("a"), Some(b"second edit".as_slice()));
    }
}

#[test]
fn transient_scan_preserves_newer_partial_write_facts() {
    let root = tempfile::tempdir().unwrap();
    let mut c =
        Coordinator::open(root.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
    let mut source = PartialScan {
        inner: Memory::default().file("a", b"base").file("z", b"base"),
        ..Default::default()
    };
    let mut guest = Memory::with_identity("guest");
    sync(&mut c, &mut source, &mut guest);
    guest.write("a", b"accepted edit");
    guest.write("z", b"pending edit");
    source.failed_write = Some(path("z"));
    assert!(
        c.synchronize("vm", &mut source, &mut guest, Direction::Bidirectional)
            .is_err()
    );
    assert_eq!(source.inner.content("a"), Some(b"accepted edit".as_slice()));
    source.failed_write = None;
    source.defer("a");
    sync(&mut c, &mut source, &mut guest);
    assert_eq!(source.inner.content("z"), Some(b"pending edit".as_slice()));
    drop(c);
    let mut c =
        Coordinator::open(root.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
    guest.write("a", b"later edit");
    source.resume();
    sync(&mut c, &mut source, &mut guest);
    assert_eq!(source.inner.content("a"), Some(b"later edit".as_slice()));
    assert_eq!(guest.content("a"), Some(b"later edit".as_slice()));
}

#[test]
fn deferred_scan_protection_expands_through_prior_hardlinks() {
    let root = tempfile::tempdir().unwrap();
    let mut c =
        Coordinator::open(root.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
    let mut source = PartialScan {
        inner: Memory::default().file("a", b"base").file("b", b"base"),
        ..Default::default()
    };
    source.inner.manifest.get_mut(&path("b")).unwrap().hardlink = Some(path("a"));
    let mut guest = Memory::with_identity("guest");
    sync(&mut c, &mut source, &mut guest);
    source.defer("a");
    source.skipped.push(path("b"));
    guest.write("b", b"guest edit");
    sync(&mut c, &mut source, &mut guest);
    assert_eq!(source.inner.content("b"), Some(b"base".as_slice()));
    assert_eq!(guest.content("b"), Some(b"guest edit".as_slice()));
    source.resume();
    sync(&mut c, &mut source, &mut guest);
    assert_eq!(source.inner.content("b"), Some(b"guest edit".as_slice()));
}

#[test]
fn invalid_or_over_limit_deferred_scan_protection_fails_closed() {
    for deferred in [vec![path("missing")], vec![path("a"), path("b")]] {
        let root = tempfile::tempdir().unwrap();
        let limits = Limits {
            max_entries: 1,
            ..Limits::default()
        };
        let mut c = Coordinator::open(root.path(), limits, ConflictPolicy::HostWins).unwrap();
        let mut source = PartialScan {
            skipped: vec![path("a")],
            deferred,
            ..Default::default()
        };
        let mut guest = Memory::with_identity("guest");
        assert!(
            c.synchronize("vm", &mut source, &mut guest, Direction::Bidirectional)
                .is_err()
        );
        assert!(guest.manifest.is_empty());
    }
}

#[test]
fn restored_transient_subtree_is_bounded_before_healthy_writes() {
    let root = tempfile::tempdir().unwrap();
    let limits = Limits {
        max_entries: 3,
        ..Limits::default()
    };
    let mut c = Coordinator::open(root.path(), limits, ConflictPolicy::HostWins).unwrap();
    let mut source = PartialScan {
        inner: Memory::default()
            .directory("dir")
            .file("dir/a", b"a")
            .file("dir/b", b"b"),
        ..Default::default()
    };
    let mut guest = Memory::with_identity("guest");
    sync(&mut c, &mut source, &mut guest);
    source.defer("dir");
    source.inner.write("new", b"new");
    assert!(
        c.synchronize("vm", &mut source, &mut guest, Direction::Bidirectional)
            .is_err()
    );
    assert!(!guest.has("new"));
    assert_eq!(guest.content("dir/a"), Some(b"a".as_slice()));
    assert_eq!(guest.content("dir/b"), Some(b"b".as_slice()));
}
