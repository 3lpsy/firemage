use crate::common;
use crate::common::{Memory, path};
use firemage_mount_sync::{
    Coordinator, Endpoint, OperationContext, WorkInterruption, changed, work_interruption_kind,
};
use firemage_mount_types::{
    ConflictPolicy, Direction, Entry, EntryKind, Limits, Manifest, RelativePath,
};
use std::io::{self, Read, Write};

struct Source {
    inner: Memory,
    reads: Vec<RelativePath>,
    reads_before_scan: Vec<usize>,
    changing: Option<RelativePath>,
    slow: bool,
}
impl Endpoint for Source {
    fn scan(&mut self) -> io::Result<Manifest> {
        self.reads_before_scan.push(self.reads.len());
        self.inner.scan()
    }
    fn read(
        &mut self,
        path: &RelativePath,
        entry: &Entry,
        output: &mut dyn Write,
    ) -> io::Result<()> {
        self.reads.push(path.clone());
        if self.changing.as_ref() == Some(path) {
            output.write_all(b"p")?;
            return Err(changed("file changed after a partial capture"));
        }
        if self.slow {
            std::thread::sleep(std::time::Duration::from_millis(55));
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
fn trailing_symlink_keeps_the_last_file_yield_boundary_and_verified_staging_credit() {
    let root = tempfile::tempdir().unwrap();
    let limits = Limits::default();
    let context = OperationContext::new(&limits, None).unwrap();
    context.request_yield();
    let mut coordinator =
        Coordinator::open(root.path(), limits.clone(), ConflictPolicy::HostWins).unwrap();
    coordinator.set_operation_context(Some(context.clone()));
    let mut source = Source {
        inner: Memory::default().directory("dir").file("a", b"payload"),
        reads: Vec::new(),
        reads_before_scan: Vec::new(),
        changing: None,
        slow: true,
    };
    let link = Entry {
        kind: EntryKind::Symlink {
            target: b"a".to_vec(),
        },
        ..common::file_entry(b"")
    };
    source.inner.manifest.insert(path("z"), link.clone());
    let mut guest = Memory::with_identity("guest");
    let error = coordinator
        .synchronize("guest", &mut source, &mut guest, Direction::HostToVm)
        .unwrap_err();
    assert_eq!(
        work_interruption_kind(&error),
        Some(WorkInterruption::Yielded)
    );
    assert!(guest.manifest.is_empty());
    assert_eq!(source.reads, [path("a")]);
    let activity = context.activity().unwrap();
    assert_eq!(activity.metrics.staging_bytes_ready, 7);
    assert_eq!(activity.metrics.staging_bytes_total, 7);
    assert_eq!(activity.bytes_staged, 7);
    drop(coordinator);

    let context = OperationContext::new(&limits, None).unwrap();
    let mut coordinator = Coordinator::open(root.path(), limits, ConflictPolicy::HostWins).unwrap();
    coordinator.set_operation_context(Some(context.clone()));
    source.slow = false;
    coordinator
        .synchronize("guest", &mut source, &mut guest, Direction::HostToVm)
        .unwrap();
    assert_eq!(source.reads, [path("a")]);
    assert_eq!(guest.content("a"), Some(b"payload".as_slice()));
    assert_eq!(guest.manifest[&path("dir")].kind, EntryKind::Directory);
    assert_eq!(guest.manifest[&path("z")], link);
    let activity = context.activity().unwrap();
    assert_eq!(activity.metrics.staging_bytes_ready, 7);
    assert_eq!(activity.metrics.staging_bytes_total, 7);
    assert_eq!(activity.metrics.recovery_bytes_verified, 7);
    assert_eq!(activity.bytes_staged, 0);
}

#[test]
fn changed_first_path_still_stages_a_later_copy_before_replanning() {
    let root = tempfile::tempdir().unwrap();
    let limits = Limits::default();
    let context = OperationContext::new(&limits, None).unwrap();
    let mut coordinator = Coordinator::open(root.path(), limits, ConflictPolicy::HostWins).unwrap();
    coordinator.set_operation_context(Some(context.clone()));
    let mut source = Source {
        inner: Memory::default()
            .file("a", b"payload")
            .file("b", b"payload")
            .file("c", b"payload"),
        reads: Vec::new(),
        reads_before_scan: Vec::new(),
        changing: Some(path("a")),
        slow: false,
    };
    let mut guest = Memory::with_identity("guest");
    coordinator
        .synchronize("guest", &mut source, &mut guest, Direction::HostToVm)
        .unwrap();
    assert_eq!(source.reads, [path("a"), path("b")]);
    assert_eq!(source.reads_before_scan, [0, 2]);
    assert!(!guest.has("a"));
    assert_eq!(guest.content("b"), Some(b"payload".as_slice()));
    assert_eq!(guest.content("c"), Some(b"payload".as_slice()));
    assert_eq!(coordinator.deferred_issues()[0].1.path, path("a"));
    let activity = context.activity().unwrap();
    assert_eq!(activity.metrics.staging_bytes_ready, 7);
    assert_eq!(activity.metrics.staging_bytes_total, 7);
    assert_eq!(activity.bytes_staged, 8);
}
