use crate::common;
use crate::common::Memory;
use firemage_mount_sync::{
    Coordinator, Endpoint, OperationContext, WorkInterruption, work_interruption_kind,
};
use firemage_mount_types::{ConflictPolicy, Direction, Entry, Limits, Manifest, RelativePath};
use std::{
    io::{self, Read, Write},
    path::PathBuf,
    sync::{Arc, Mutex},
};

struct SharedGuest(Arc<Mutex<Memory>>);
impl Endpoint for SharedGuest {
    fn is_local(&self) -> bool {
        true
    }
    fn tree_identity(&self) -> Option<&str> {
        Some("guest")
    }
    fn scan(&mut self) -> io::Result<Manifest> {
        self.0.lock().unwrap().scan()
    }
    fn read(
        &mut self,
        path: &RelativePath,
        expected: &Entry,
        output: &mut dyn Write,
    ) -> io::Result<()> {
        self.0.lock().unwrap().read(path, expected, output)
    }
    fn apply(
        &mut self,
        path: &RelativePath,
        expected: Option<&Entry>,
        desired: &Entry,
        input: &mut dyn Read,
    ) -> io::Result<Entry> {
        self.0.lock().unwrap().apply(path, expected, desired, input)
    }
    fn remove(&mut self, path: &RelativePath, expected: &Entry) -> io::Result<()> {
        self.0.lock().unwrap().remove(path, expected)
    }
}

struct WatchedSource {
    inner: Memory,
    guest: Arc<Mutex<Memory>>,
    root: PathBuf,
    fail_late: bool,
    disappear_late: bool,
    interrupt_at: Option<(RelativePath, WorkInterruption)>,
    later_reads: usize,
    observed_prefix: bool,
}
impl Endpoint for WatchedSource {
    fn is_local(&self) -> bool {
        true
    }
    fn scan(&mut self) -> io::Result<Manifest> {
        self.inner.scan()
    }
    fn read(
        &mut self,
        path: &RelativePath,
        expected: &Entry,
        output: &mut dyn Write,
    ) -> io::Result<()> {
        if path == &common::path("file-00128") {
            self.later_reads += 1;
            if !self.observed_prefix {
                let guest = self.guest.lock().unwrap();
                assert_eq!(
                    guest.manifest.len(),
                    128,
                    "later capture began before the first window applied"
                );
                assert_eq!(
                    guest.content("file-00000"),
                    self.inner.content("file-00000")
                );
                let retained = std::fs::read_dir(self.root.join("objects"))?
                    .try_fold(0u64, |total, entry| {
                        Ok::<_, io::Error>(total + entry?.metadata()?.len())
                    })?;
                assert!(
                    retained < 65536,
                    "completed window still occupies recovery storage: {retained}"
                );
                self.observed_prefix = true;
            }
            if self.fail_late {
                return Err(io::Error::other("late supplier read failed"));
            }
            if self.disappear_late {
                self.disappear_late = false;
                self.inner.manifest.remove(path);
                self.inner.contents.remove(path);
                return Err(firemage_mount_sync::changed("later supplier disappeared"));
            }
        }
        if let Some((interrupted_path, kind)) = &self.interrupt_at
            && path == interrupted_path
        {
            return Err(firemage_mount_sync::work_interruption(*kind));
        }
        self.inner.read(path, expected, output)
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

fn source(count: usize, size: usize, root: PathBuf, guest: Arc<Mutex<Memory>>) -> WatchedSource {
    let mut inner = Memory::default();
    for index in 0..count {
        let mut content = vec![0; size];
        content[..4].copy_from_slice(&(index as u32).to_le_bytes());
        inner.write(&format!("file-{index:05}"), &content);
    }
    WatchedSource {
        inner,
        guest,
        root,
        fail_late: false,
        disappear_late: false,
        interrupt_at: None,
        later_reads: 0,
        observed_prefix: false,
    }
}

#[test]
fn first_window_is_durable_and_collected_before_later_capture_with_duplicate_credit() {
    let root = tempfile::tempdir().unwrap();
    let limits = Limits::default();
    let context = OperationContext::new(&limits, None).unwrap();
    let shared = Arc::new(Mutex::new(Memory::default()));
    let mut guest = SharedGuest(shared.clone());
    let mut source = source(260, 65536, root.path().into(), shared.clone());
    let duplicate = source.inner.content("file-00000").unwrap().to_vec();
    source.inner.write("file-00128", &duplicate);
    let mut coordinator = Coordinator::open(root.path(), limits, ConflictPolicy::HostWins).unwrap();
    coordinator.set_operation_context(Some(context.clone()));
    coordinator
        .synchronize("vm", &mut source, &mut guest, Direction::HostToVm)
        .unwrap();
    assert!(source.observed_prefix);
    assert_eq!(shared.lock().unwrap().contents, source.inner.contents);
    let metrics = context.activity().unwrap();
    assert_eq!(metrics.metrics.staging_bytes_total, 259 * 65536);
    assert_eq!(metrics.metrics.staging_bytes_ready, 259 * 65536);
    assert_eq!(metrics.bytes_staged, 260 * 65536);
    assert_eq!(metrics.operations_completed, 260);
    assert!(metrics.metrics.first_durable_effect_ns.is_some());
}

#[test]
fn late_capture_failure_settles_prior_effects_before_reopen_and_opposing_edit() {
    for policy in [ConflictPolicy::HostWins, ConflictPolicy::VmWins] {
        let root = tempfile::tempdir().unwrap();
        let shared = Arc::new(Mutex::new(Memory::default()));
        let mut guest = SharedGuest(shared.clone());
        let mut source = source(129, 64, root.path().into(), shared.clone());
        source.fail_late = true;
        let mut coordinator = Coordinator::open(root.path(), Limits::default(), policy).unwrap();
        assert!(
            coordinator
                .synchronize("vm", &mut source, &mut guest, Direction::HostToVm)
                .is_err()
        );
        assert!(source.observed_prefix);
        assert_eq!(shared.lock().unwrap().manifest.len(), 128);
        assert!(!root.path().join("progress/active.json").exists());
        drop(coordinator);
        shared
            .lock()
            .unwrap()
            .write("file-00000", b"guest edited accepted content");
        source.fail_late = false;
        let mut reopened = Coordinator::open(root.path(), Limits::default(), policy).unwrap();
        reopened
            .synchronize("vm", &mut source, &mut guest, Direction::Bidirectional)
            .unwrap();
        assert_eq!(
            source.inner.content("file-00000"),
            Some(b"guest edited accepted content".as_slice())
        );
        assert_eq!(shared.lock().unwrap().contents, source.inner.contents);
    }
}

#[test]
fn disappeared_later_supplier_defers_only_unapplied_content_after_prefix_collection() {
    let root = tempfile::tempdir().unwrap();
    let shared = Arc::new(Mutex::new(Memory::default()));
    let mut guest = SharedGuest(shared.clone());
    let mut source = source(130, 64, root.path().into(), shared.clone());
    source.disappear_late = true;
    let mut coordinator =
        Coordinator::open(root.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
    coordinator
        .synchronize("vm", &mut source, &mut guest, Direction::HostToVm)
        .unwrap();
    assert!(source.observed_prefix);
    assert!(!shared.lock().unwrap().has("file-00128"));
    assert!(shared.lock().unwrap().has("file-00129"));
    assert_eq!(
        coordinator.deferred_issues()[0].1.path,
        common::path("file-00128")
    );
    drop(coordinator);
    shared
        .lock()
        .unwrap()
        .write("file-00000", b"new guest edit");
    source
        .inner
        .write("file-00128", b"supplier reappeared with new content");
    let mut reopened =
        Coordinator::open(root.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
    reopened
        .synchronize("vm", &mut source, &mut guest, Direction::Bidirectional)
        .unwrap();
    assert_eq!(
        source.inner.content("file-00000"),
        Some(b"new guest edit".as_slice())
    );
    assert_eq!(shared.lock().unwrap().contents, source.inner.contents);
}

#[test]
fn later_capture_interruption_preserves_accepted_facts_and_only_complete_staged_inputs() {
    for kind in [
        WorkInterruption::Yielded,
        WorkInterruption::BudgetExhausted,
        WorkInterruption::Canceled,
    ] {
        let root = tempfile::tempdir().unwrap();
        let shared = Arc::new(Mutex::new(Memory::default()));
        let mut guest = SharedGuest(shared.clone());
        let mut source = source(130, 64, root.path().into(), shared.clone());
        source.interrupt_at = Some((common::path("file-00129"), kind));
        let mut coordinator =
            Coordinator::open(root.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
        let error = coordinator
            .synchronize("vm", &mut source, &mut guest, Direction::HostToVm)
            .unwrap_err();
        assert_eq!(work_interruption_kind(&error), Some(kind));
        assert_eq!(shared.lock().unwrap().manifest.len(), 128);
        assert_eq!(source.later_reads, 1);
        drop(coordinator);
        shared
            .lock()
            .unwrap()
            .write("file-00000", b"guest edit after interrupted capture");
        source.interrupt_at = None;
        let mut reopened =
            Coordinator::open(root.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
        reopened
            .synchronize("vm", &mut source, &mut guest, Direction::Bidirectional)
            .unwrap();
        assert_eq!(
            source.inner.content("file-00000"),
            Some(b"guest edit after interrupted capture".as_slice())
        );
        assert_eq!(shared.lock().unwrap().contents, source.inner.contents);
        // Explicit cancellation discards temporary captures; cooperative interruptions retain them.
        assert_eq!(
            source.later_reads,
            if kind == WorkInterruption::Canceled {
                2
            } else {
                1
            }
        );
    }
}
