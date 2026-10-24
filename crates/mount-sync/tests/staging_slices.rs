mod support;
use firemage_mount_sync::{
    Coordinator, Endpoint, OperationContext, WorkInterruption, work_interruption_kind,
};
use firemage_mount_types::{ConflictPolicy, Direction, Entry, Limits, Manifest, RelativePath};
use std::io::{self, Read, Write};
use support::Memory;

struct SlowSource {
    inner: Memory,
    reads: usize,
    hot: Vec<String>,
}
impl Endpoint for SlowSource {
    fn scan(&mut self) -> io::Result<Manifest> {
        self.inner.scan()
    }
    fn read(
        &mut self,
        path: &RelativePath,
        entry: &Entry,
        output: &mut dyn Write,
    ) -> io::Result<()> {
        self.reads += 1;
        if self.hot.iter().any(|hot| path.as_bytes() == hot.as_bytes()) {
            return Err(firemage_mount_sync::endpoint_error(
                firemage_mount_sync::EndpointErrorKind::Changed,
                "file is changing",
            ));
        }
        std::thread::sleep(std::time::Duration::from_millis(55));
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
fn yield_context(limits: &Limits) -> OperationContext {
    let context = OperationContext::new(limits, None).unwrap();
    context.request_yield();
    context
}
#[test]
fn staged_prefix_survives_restart_and_another_attachment_then_revalidates_source() {
    let root = tempfile::tempdir().unwrap();
    let limits = Limits::default();
    let mut c = Coordinator::open(root.path(), limits.clone(), ConflictPolicy::HostWins).unwrap();
    let mut source = SlowSource {
        inner: Memory::default().file("a", b"old-a").file("b", b"old-b"),
        reads: 0,
        hot: vec![],
    };
    let mut first = Memory::with_identity("first");
    c.set_operation_context(Some(yield_context(&limits)));
    let error = c
        .synchronize("first", &mut source, &mut first, Direction::Bidirectional)
        .unwrap_err();
    assert_eq!(
        work_interruption_kind(&error),
        Some(WorkInterruption::Yielded)
    );
    assert!(first.manifest.is_empty());
    assert_eq!(source.reads, 1);
    drop(c);
    let mut c = Coordinator::open(root.path(), limits.clone(), ConflictPolicy::HostWins).unwrap();
    let mut second = Memory::with_identity("second");
    c.synchronize("second", &mut source, &mut second, Direction::Bidirectional)
        .unwrap();
    assert_eq!(
        std::fs::read_dir(root.path().join("objects"))
            .unwrap()
            .count(),
        1
    );
    source.inner.write("a", b"new-a");
    c.synchronize("first", &mut source, &mut first, Direction::Bidirectional)
        .unwrap();
    assert_eq!(first.content("a"), Some(b"new-a".as_slice()));
    assert_eq!(first.content("b"), Some(b"old-b".as_slice()));
    assert_eq!(
        std::fs::read_dir(root.path().join("objects"))
            .unwrap()
            .count(),
        0
    );
}
#[test]
fn hot_capture_defers_changed_file_and_preserves_old_baseline() {
    let root = tempfile::tempdir().unwrap();
    let mut c =
        Coordinator::open(root.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
    let mut source = SlowSource {
        inner: Memory::default()
            .file("a", b"old")
            .file("stable", b"old stable"),
        reads: 0,
        hot: vec![],
    };
    let mut guest = Memory::with_identity("guest");
    c.synchronize("guest", &mut source, &mut guest, Direction::Bidirectional)
        .unwrap();
    source.inner.write("a", b"new");
    source.inner.write("stable", b"new stable");
    source.hot = vec!["a".into()];
    c.synchronize("guest", &mut source, &mut guest, Direction::Bidirectional)
        .unwrap();
    assert_eq!(guest.content("a"), Some(b"old".as_slice()));
    assert_eq!(guest.content("stable"), Some(b"new stable".as_slice()));
    assert!(!c.deferred_issues().is_empty());
    source.hot.clear();
    c.synchronize("guest", &mut source, &mut guest, Direction::Bidirectional)
        .unwrap();
    assert_eq!(guest.content("a"), Some(b"new".as_slice()));
}
#[test]
fn cancel_and_forget_release_only_their_staging_pins() {
    let root = tempfile::tempdir().unwrap();
    let limits = Limits::default();
    let mut c = Coordinator::open(root.path(), limits.clone(), ConflictPolicy::HostWins).unwrap();
    let mut source = SlowSource {
        inner: Memory::default().file("a", b"a").file("b", b"b"),
        reads: 0,
        hot: vec![],
    };
    let mut guest = Memory::with_identity("guest");
    c.set_operation_context(Some(yield_context(&limits)));
    assert!(
        c.synchronize("guest", &mut source, &mut guest, Direction::Bidirectional)
            .is_err()
    );
    c.cancel_staging("guest").unwrap();
    assert_eq!(
        std::fs::read_dir(root.path().join("objects"))
            .unwrap()
            .count(),
        0
    );
    c.set_operation_context(Some(yield_context(&limits)));
    assert!(
        c.synchronize("guest", &mut source, &mut guest, Direction::Bidirectional)
            .is_err()
    );
    c.forget("guest").unwrap();
    assert_eq!(
        std::fs::read_dir(root.path().join("objects"))
            .unwrap()
            .count(),
        0
    );
}

#[test]
fn shared_quota_does_not_evict_another_attachments_staged_content() {
    let root = tempfile::tempdir().unwrap();
    let limits = Limits {
        max_file_bytes: 4,
        max_total_bytes: 8,
        ..Limits::default()
    };
    let mut c = Coordinator::open(root.path(), limits.clone(), ConflictPolicy::HostWins).unwrap();
    let mut source = SlowSource {
        inner: Memory::default(),
        reads: 0,
        hot: vec![],
    };
    for index in 0..4 {
        source.inner.write("a", &[index; 4]);
        source.inner.write("b", &[index + 10; 4]);
        let mut guest = Memory::with_identity(&format!("guest-{index}"));
        c.set_operation_context(Some(yield_context(&limits)));
        let error = c
            .synchronize(
                &format!("guest-{index}"),
                &mut source,
                &mut guest,
                Direction::Bidirectional,
            )
            .unwrap_err();
        assert_eq!(
            work_interruption_kind(&error),
            Some(WorkInterruption::Yielded)
        );
        assert!(guest.manifest.is_empty());
    }
    assert_eq!(
        std::fs::read_dir(root.path().join("objects"))
            .unwrap()
            .count(),
        4
    );
    source.inner.write("a", b"full");
    source.inner.write("b", b"more");
    let mut guest = Memory::with_identity("other");
    let error = c
        .synchronize("other", &mut source, &mut guest, Direction::Bidirectional)
        .unwrap_err();
    assert!(error.to_string().contains("quota"));
    assert!(guest.manifest.is_empty());
    assert_eq!(
        std::fs::read_dir(root.path().join("objects"))
            .unwrap()
            .count(),
        4
    );
}

#[test]
fn deferred_capture_preserves_another_vms_accepted_source_origin() {
    for changes_healthy_file in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let mut c =
            Coordinator::open(root.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
        let mut source = SlowSource {
            inner: Memory::default().file("a", b"base").file("stable", b"base"),
            reads: 0,
            hot: vec![],
        };
        let mut first = Memory::with_identity("first");
        let mut second = Memory::with_identity("second");
        c.synchronize("first", &mut source, &mut first, Direction::Bidirectional)
            .unwrap();
        c.synchronize("second", &mut source, &mut second, Direction::Bidirectional)
            .unwrap();
        first.write("a", b"first edit");
        c.synchronize("first", &mut source, &mut first, Direction::Bidirectional)
            .unwrap();
        source.hot.push("a".into());
        if changes_healthy_file {
            source.inner.write("stable", b"new healthy file");
        }
        c.synchronize("second", &mut source, &mut second, Direction::Bidirectional)
            .unwrap();
        assert_eq!(second.content("a"), Some(b"base".as_slice()));
        drop(c);
        let mut c =
            Coordinator::open(root.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
        second.write("a", b"second edit");
        source.hot.clear();
        c.synchronize("second", &mut source, &mut second, Direction::Bidirectional)
            .unwrap();
        assert_eq!(source.inner.content("a"), Some(b"second edit".as_slice()));
        assert_eq!(second.content("a"), Some(b"second edit".as_slice()));
    }
}
