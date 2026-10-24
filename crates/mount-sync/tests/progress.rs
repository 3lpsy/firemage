mod support;
use firemage_mount_sync::{Coordinator, Endpoint};
use firemage_mount_types::{ConflictPolicy, Direction, Entry, Limits, Manifest, RelativePath};
use std::io::{self, Read, Write};
use support::{Memory, path};
struct FailLater {
    inner: Memory,
    fail: bool,
    lost_ack: bool,
}
impl Endpoint for FailLater {
    fn tree_identity(&self) -> Option<&str> {
        self.inner.tree_identity()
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
        self.inner.read(path, entry, output)
    }
    fn apply(
        &mut self,
        path: &RelativePath,
        expected: Option<&Entry>,
        desired: &Entry,
        input: &mut dyn Read,
    ) -> io::Result<Entry> {
        if self.fail && path.as_bytes() == b"z" {
            return Err(io::Error::other("later operation failed"));
        }
        let applied = self.inner.apply(path, expected, desired, input)?;
        if self.lost_ack {
            self.lost_ack = false;
            return Err(io::Error::other("lost apply ACK"));
        }
        Ok(applied)
    }
    fn remove(&mut self, path: &RelativePath, expected: &Entry) -> io::Result<()> {
        self.inner.remove(path, expected)
    }
}
#[test]
fn accepted_host_copy_does_not_turn_later_guest_edit_into_a_host_wins_conflict() {
    let state = tempfile::tempdir().unwrap();
    let mut c =
        Coordinator::open(state.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
    let mut source = Memory::default().file("a", b"old").file("z", b"old");
    let mut guest = FailLater {
        inner: Memory::with_identity("guest"),
        fail: false,
        lost_ack: false,
    };
    c.synchronize("a", &mut source, &mut guest, Direction::Bidirectional)
        .unwrap();
    source.write("a", b"host copy");
    source.write("z", b"host z");
    guest.fail = true;
    assert!(
        c.synchronize("a", &mut source, &mut guest, Direction::Bidirectional)
            .is_err()
    );
    assert_eq!(guest.inner.content("a"), Some(&b"host copy"[..]));
    guest.inner.write("a", b"later guest");
    guest.fail = false;
    drop(c);
    let mut c =
        Coordinator::open(state.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
    c.synchronize("a", &mut source, &mut guest, Direction::Bidirectional)
        .unwrap();
    assert_eq!(source.content("a"), Some(&b"later guest"[..]));
    assert_eq!(guest.inner.content("a"), Some(&b"later guest"[..]));
}
#[test]
fn accepted_guest_copy_does_not_turn_later_host_edit_into_a_vm_wins_conflict() {
    let state = tempfile::tempdir().unwrap();
    let mut c = Coordinator::open(state.path(), Limits::default(), ConflictPolicy::VmWins).unwrap();
    let mut source = FailLater {
        inner: Memory::default().file("a", b"old").file("z", b"old"),
        fail: false,
        lost_ack: false,
    };
    let mut guest = Memory::with_identity("guest");
    c.synchronize("a", &mut source, &mut guest, Direction::Bidirectional)
        .unwrap();
    guest.write("a", b"guest copy");
    guest.write("z", b"guest z");
    source.fail = true;
    assert!(
        c.synchronize("a", &mut source, &mut guest, Direction::Bidirectional)
            .is_err()
    );
    source.inner.write("a", b"later host");
    source.fail = false;
    drop(c);
    let mut c = Coordinator::open(state.path(), Limits::default(), ConflictPolicy::VmWins).unwrap();
    c.synchronize("a", &mut source, &mut guest, Direction::Bidirectional)
        .unwrap();
    assert_eq!(guest.content("a"), Some(&b"later host"[..]));
}
#[test]
fn another_attachment_runs_without_consuming_owner_comparisons() {
    let state = tempfile::tempdir().unwrap();
    let mut c =
        Coordinator::open(state.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
    let mut source = FailLater {
        inner: Memory::default().file("a", b"old").file("z", b"old"),
        fail: false,
        lost_ack: false,
    };
    let mut a = Memory::with_identity("a");
    let mut b = Memory::with_identity("b");
    c.synchronize("a", &mut source, &mut a, Direction::Bidirectional)
        .unwrap();
    c.synchronize("b", &mut source, &mut b, Direction::Bidirectional)
        .unwrap();
    a.write("a", b"a accepted");
    a.write("z", b"a z");
    source.fail = true;
    assert!(
        c.synchronize("a", &mut source, &mut a, Direction::Bidirectional)
            .is_err()
    );
    source.fail = false;
    b.write("a", b"b edit");
    c.synchronize("b", &mut source, &mut b, Direction::Bidirectional)
        .unwrap();
    c.synchronize("a", &mut source, &mut a, Direction::Bidirectional)
        .unwrap();
    assert_eq!(source.inner.content("a"), Some(&b"b edit"[..]));
    assert_eq!(a.content("a"), Some(&b"b edit"[..]));
}
#[test]
fn uncertain_ack_rescans_before_applying_current_conflict_policy() {
    let state = tempfile::tempdir().unwrap();
    let mut c =
        Coordinator::open(state.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
    let mut source = Memory::default().file("a", b"old");
    let mut guest = FailLater {
        inner: Memory::with_identity("guest"),
        fail: false,
        lost_ack: false,
    };
    c.synchronize("a", &mut source, &mut guest, Direction::Bidirectional)
        .unwrap();
    source.write("a", b"host intended");
    guest.lost_ack = true;
    assert!(
        c.synchronize("a", &mut source, &mut guest, Direction::Bidirectional)
            .is_err()
    );
    guest.inner.write("a", b"external after ACK loss");
    c.synchronize("a", &mut source, &mut guest, Direction::Bidirectional)
        .unwrap();
    assert_eq!(guest.inner.content("a"), Some(&b"host intended"[..]));
}

struct ChangedCapture {
    inner: Memory,
    changed: bool,
}
impl Endpoint for ChangedCapture {
    fn scan(&mut self) -> io::Result<Manifest> {
        self.inner.scan()
    }
    fn read(
        &mut self,
        entry_path: &RelativePath,
        entry: &Entry,
        output: &mut dyn Write,
    ) -> io::Result<()> {
        if self.changed && entry_path == &path("z") {
            output.write_all(b"partial")?;
            return Err(firemage_mount_sync::changed(
                "capture changed after partial bytes",
            ));
        }
        self.inner.read(entry_path, entry, output)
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
fn partial_changed_capture_is_discarded_without_losing_earlier_accepted_comparisons() {
    let state = tempfile::tempdir().unwrap();
    let mut coordinator =
        Coordinator::open(state.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
    let mut source = ChangedCapture {
        inner: Memory::default().file("a", b"old").file("z", b"old"),
        changed: false,
    };
    let mut guest = FailLater {
        inner: Memory::with_identity("guest"),
        fail: false,
        lost_ack: false,
    };
    coordinator
        .synchronize("vm", &mut source, &mut guest, Direction::Bidirectional)
        .unwrap();
    source.inner.write("a", b"accepted host a");
    source.inner.write("z", b"host z");
    guest.fail = true;
    assert!(
        coordinator
            .synchronize("vm", &mut source, &mut guest, Direction::Bidirectional)
            .is_err()
    );
    guest.fail = false;
    guest.inner.write("a", b"guest edit after accepted copy");
    source
        .inner
        .write("z", b"new z cannot be captured completely");
    source.changed = true;
    coordinator
        .synchronize("vm", &mut source, &mut guest, Direction::Bidirectional)
        .unwrap();
    assert!(!coordinator.deferred_issues().is_empty());
    assert_eq!(
        source.inner.content("a"),
        Some(b"guest edit after accepted copy".as_slice())
    );
    assert!(!state.path().join("transfer.next").exists());
    let firemage_mount_types::EntryKind::File { digest, .. } =
        source.inner.manifest[&path("z")].kind
    else {
        unreachable!()
    };
    assert!(
        !state
            .path()
            .join("objects")
            .join(hex::encode(digest))
            .exists()
    );
    drop(coordinator);
    let mut coordinator =
        Coordinator::open(state.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
    source.changed = false;
    coordinator
        .synchronize("vm", &mut source, &mut guest, Direction::Bidirectional)
        .unwrap();
    assert_eq!(
        source.inner.content("a"),
        Some(&b"guest edit after accepted copy"[..])
    );
}

#[test]
fn unchanged_binding_renewal_preserves_partial_accepted_work_and_uncertain_ack() {
    for lost_ack in [false, true] {
        let state = tempfile::tempdir().unwrap();
        let mut c =
            Coordinator::open(state.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
        let mut source = Memory::default().file("a", b"old").file("z", b"old");
        let mut guest = FailLater {
            inner: Memory::with_identity("guest"),
            fail: false,
            lost_ack: false,
        };
        c.set_binding_generation("target", 1);
        c.synchronize("target", &mut source, &mut guest, Direction::Bidirectional)
            .unwrap();
        source.write("a", b"host copy");
        source.write("z", b"host z");
        guest.fail = !lost_ack;
        guest.lost_ack = lost_ack;
        assert!(
            c.synchronize("target", &mut source, &mut guest, Direction::Bidirectional)
                .is_err()
        );
        guest.inner.write("a", b"later guest");
        guest.fail = false;
        drop(c);
        let mut c =
            Coordinator::open(state.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
        c.renew_binding_generation("target", 1, 2).unwrap();
        c.synchronize("target", &mut source, &mut guest, Direction::Bidirectional)
            .unwrap();
        let expected = if lost_ack {
            b"host copy".as_slice()
        } else {
            b"later guest".as_slice()
        };
        assert_eq!(source.content("a"), Some(expected));
        assert_eq!(guest.inner.content("a"), Some(expected));
        assert_eq!(guest.inner.content("z"), Some(b"host z".as_slice()));
    }
}
