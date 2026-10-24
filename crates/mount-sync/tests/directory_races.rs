mod support;
use firemage_mount_sync::{Coordinator, Endpoint, EndpointErrorKind, endpoint_error, is_changed};
use firemage_mount_types::{ConflictPolicy, Direction, Entry, Limits, Manifest, RelativePath};
use std::io::{self, Read, Write};
use support::{Memory, path};

struct BusyDirectory {
    inner: Memory,
    visible: bool,
    skipped: Vec<RelativePath>,
    proofs: usize,
    unrelated_edit: bool,
}
impl Endpoint for BusyDirectory {
    fn scan(&mut self) -> io::Result<Manifest> {
        self.proofs += 1;
        self.inner.scan()
    }
    fn skipped(&self) -> &[RelativePath] {
        &self.skipped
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
        self.inner.apply(path, expected, desired, input)
    }
    fn remove(&mut self, entry_path: &RelativePath, expected: &Entry) -> io::Result<()> {
        if entry_path == &path("d") {
            if self.visible {
                self.inner.write("d/new", b"created during removal");
            } else {
                self.skipped = vec![path("d/socket")];
            }
            if self.unrelated_edit {
                self.inner.write("other", b"changed during directory proof");
                self.unrelated_edit = false;
            }
            return Err(endpoint_error(
                EndpointErrorKind::DirectoryNotEmpty,
                "concurrent child",
            ));
        }
        self.inner.remove(entry_path, expected)
    }
}
#[test]
fn visible_child_during_removal_retries_instead_of_acknowledging_stale_success() {
    let state = tempfile::tempdir().unwrap();
    let mut coordinator =
        Coordinator::open(state.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
    let mut source = Memory::default().directory("d");
    let mut guest = BusyDirectory {
        inner: Memory::default(),
        visible: true,
        skipped: Vec::new(),
        proofs: 0,
        unrelated_edit: false,
    };
    coordinator
        .synchronize("vm", &mut source, &mut guest, Direction::Bidirectional)
        .unwrap();
    source.manifest.clear();
    let error = coordinator
        .synchronize("vm", &mut source, &mut guest, Direction::Bidirectional)
        .unwrap_err();
    assert!(is_changed(&error));
    assert!(
        guest.proofs >= 7,
        "each removal needs a complete proof and bounded retry"
    );
    assert!(guest.inner.has("d/new"));
}
#[test]
fn skipped_only_child_keeps_directory_and_allows_a_complete_pass() {
    let state = tempfile::tempdir().unwrap();
    let mut coordinator =
        Coordinator::open(state.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
    let mut source = Memory::default().directory("d");
    let mut guest = BusyDirectory {
        inner: Memory::default(),
        visible: false,
        skipped: Vec::new(),
        proofs: 0,
        unrelated_edit: false,
    };
    coordinator
        .synchronize("vm", &mut source, &mut guest, Direction::Bidirectional)
        .unwrap();
    source.manifest.clear();
    coordinator
        .synchronize("vm", &mut source, &mut guest, Direction::Bidirectional)
        .unwrap();
    assert!(guest.inner.has("d"));
    assert_eq!(guest.proofs, 3);
    source.write("next", b"after retained directory");
    coordinator
        .synchronize("vm", &mut source, &mut guest, Direction::Bidirectional)
        .unwrap();
    assert!(guest.inner.has("next"));
}

#[test]
fn retained_directory_proof_cannot_hide_an_unrelated_concurrent_edit() {
    let state = tempfile::tempdir().unwrap();
    let mut coordinator =
        Coordinator::open(state.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
    let mut source = Memory::default().directory("d").file("other", b"initial");
    let mut guest = BusyDirectory {
        inner: Memory::default(),
        visible: false,
        skipped: Vec::new(),
        proofs: 0,
        unrelated_edit: false,
    };
    coordinator
        .synchronize("vm", &mut source, &mut guest, Direction::Bidirectional)
        .unwrap();
    source.manifest.remove(&path("d"));
    guest.unrelated_edit = true;
    coordinator
        .synchronize("vm", &mut source, &mut guest, Direction::Bidirectional)
        .unwrap();
    assert_eq!(
        source.content("other"),
        Some(&b"changed during directory proof"[..])
    );
    assert_eq!(guest.inner.content("other"), source.content("other"));
    assert!(
        guest.proofs >= 5,
        "the proof change needs another complete reconciliation"
    );
}
