mod support;

use firemage_mount_sync::{
    Coordinator, Endpoint, WorkInterruption, endpoint_context, work_interruption,
    work_interruption_kind,
};
use firemage_mount_types::{ConflictPolicy, Direction, Entry, Limits, Manifest, RelativePath};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    io::{self, Read, Write},
    path::{Path, PathBuf},
};
use support::{Memory, path};

enum Failure {
    Budget,
    WrappedBudget,
    Canceled,
    Denied,
    Timeout,
    Hard,
    Unpublish(PathBuf),
}
impl Failure {
    fn error(self) -> io::Error {
        match self {
            Self::Budget => work_interruption(WorkInterruption::BudgetExhausted),
            Self::WrappedBudget => endpoint_context(
                work_interruption(WorkInterruption::BudgetExhausted),
                "source read",
            ),
            Self::Canceled => work_interruption(WorkInterruption::Canceled),
            Self::Denied => io::Error::from(io::ErrorKind::PermissionDenied),
            Self::Timeout => io::Error::from(io::ErrorKind::TimedOut),
            Self::Hard => io::Error::other("source transport failed"),
            Self::Unpublish(root) => {
                std::fs::rename(root.join("objects"), root.join("unavailable")).unwrap();
                work_interruption(WorkInterruption::BudgetExhausted)
            }
        }
    }
}

struct FaultEndpoint {
    inner: Memory,
    reads: Vec<RelativePath>,
    read_failure: Option<Failure>,
    scan_failure: Option<Failure>,
    apply_failure: Option<Failure>,
}
impl FaultEndpoint {
    fn new(inner: Memory) -> Self {
        Self {
            inner,
            reads: Vec::new(),
            read_failure: None,
            scan_failure: None,
            apply_failure: None,
        }
    }
}
impl Endpoint for FaultEndpoint {
    fn is_local(&self) -> bool {
        true
    }
    fn tree_identity(&self) -> Option<&str> {
        self.inner.tree_identity()
    }
    fn scan(&mut self) -> io::Result<Manifest> {
        if let Some(failure) = self.scan_failure.take() {
            return Err(failure.error());
        }
        self.inner.scan()
    }
    fn read(
        &mut self,
        path: &RelativePath,
        expected: &Entry,
        output: &mut dyn Write,
    ) -> io::Result<()> {
        self.reads.push(path.clone());
        if path.as_bytes() == b"b"
            && let Some(failure) = self.read_failure.take()
        {
            output.write_all(&self.inner.contents[path][..1])?;
            return Err(failure.error());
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
        if path.as_bytes() == b"b"
            && let Some(failure) = self.apply_failure.take()
        {
            return Err(failure.error());
        }
        self.inner.apply(path, expected, desired, input)
    }
    fn remove(&mut self, path: &RelativePath, expected: &Entry) -> io::Result<()> {
        self.inner.remove(path, expected)
    }
}

fn open(root: &Path) -> Coordinator {
    open_storage(root, false)
}
fn open_storage(root: &Path, packed: bool) -> Coordinator {
    let limits = if packed {
        Limits::default()
    } else {
        Limits {
            max_file_bytes: 4 * 1024 * 1024,
            max_total_bytes: 4 * 1024 * 1024,
            ..Limits::default()
        }
    };
    Coordinator::open(root, limits, ConflictPolicy::HostWins).unwrap()
}
fn producer() -> FaultEndpoint {
    let mut endpoint = FaultEndpoint::new(
        Memory::with_identity("producer")
            .file("a", b"alpha")
            .file("b", b"bravo"),
    );
    endpoint.read_failure = Some(Failure::Budget);
    endpoint
}
fn consumer() -> FaultEndpoint {
    FaultEndpoint::new(Memory::with_identity("consumer"))
}
fn journal(root: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(root.join("journal.json")).unwrap()).unwrap()
}
fn object(root: &Path, bytes: &[u8]) -> PathBuf {
    root.join("objects")
        .join(hex::encode(Sha256::digest(bytes)))
}
fn assert_budget(error: &io::Error) {
    assert_eq!(
        work_interruption_kind(error),
        Some(WorkInterruption::BudgetExhausted)
    );
}
fn assert_prefix(root: &Path) {
    assert_eq!(std::fs::read(object(root, b"alpha")).unwrap(), b"alpha");
    assert!(!object(root, b"bravo").exists());
    assert!(!root.join("transfer.next").exists());
    assert_eq!(
        journal(root)["staging"]["target"]["digests"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn completed_capture_survives_budget_expiry_and_reopen_in_both_directions() {
    for packed in [false, true] {
        for direction in [Direction::HostToVm, Direction::VmToHost] {
            let root = tempfile::tempdir().unwrap();
            let mut coordinator = open_storage(root.path(), packed);
            let mut producer = producer();
            producer.read_failure = Some(Failure::WrappedBudget);
            let mut consumer = consumer();
            let error = match direction {
                Direction::HostToVm => {
                    coordinator.synchronize("target", &mut producer, &mut consumer, direction)
                }
                _ => coordinator.synchronize("target", &mut consumer, &mut producer, direction),
            }
            .unwrap_err();
            assert_budget(&error);
            assert!(consumer.inner.manifest.is_empty());
            assert_eq!(producer.reads, [path("a"), path("b")]);
            if packed {
                let objects: Vec<_> = std::fs::read_dir(root.path().join("objects"))
                    .unwrap()
                    .map(|entry| entry.unwrap().path())
                    .collect();
                assert_eq!(objects.len(), 1);
                assert_eq!(objects[0].extension().unwrap(), "pack");
                let bytes = std::fs::read(&objects[0]).unwrap();
                assert_eq!(&bytes[32..37], b"alpha");
                assert_eq!(bytes.len(), 32 + 5 + 48 + 64);
                assert_eq!(
                    journal(root.path())["staging"]["target"]["digests"]
                        .as_array()
                        .unwrap()
                        .len(),
                    1
                );
            } else {
                assert_prefix(root.path());
            }
            drop(coordinator);

            let mut coordinator = open_storage(root.path(), packed);
            match direction {
                Direction::HostToVm => {
                    coordinator.synchronize("target", &mut producer, &mut consumer, direction)
                }
                _ => coordinator.synchronize("target", &mut consumer, &mut producer, direction),
            }
            .unwrap();
            assert_eq!(producer.reads, [path("a"), path("b"), path("b")]);
            assert_eq!(consumer.inner.content("a"), Some(b"alpha".as_slice()));
            assert_eq!(consumer.inner.content("b"), Some(b"bravo".as_slice()));
            assert_eq!(
                std::fs::read_dir(root.path().join("objects"))
                    .unwrap()
                    .count(),
                0
            );
        }
    }
}

#[test]
fn source_and_guest_scan_expiry_preserve_previously_durable_capture() {
    let root = tempfile::tempdir().unwrap();
    let mut coordinator = open(root.path());
    let mut source = producer();
    let mut guest = consumer();
    assert_budget(
        &coordinator
            .synchronize("target", &mut source, &mut guest, Direction::HostToVm)
            .unwrap_err(),
    );
    for source_scan in [true, false] {
        if source_scan {
            source.scan_failure = Some(Failure::Budget);
        } else {
            guest.scan_failure = Some(Failure::WrappedBudget);
        }
        assert_budget(
            &coordinator
                .synchronize("target", &mut source, &mut guest, Direction::HostToVm)
                .unwrap_err(),
        );
        assert_prefix(root.path());
        assert_eq!(source.reads, [path("a"), path("b")]);
        drop(coordinator);
        coordinator = open(root.path());
    }
    coordinator
        .synchronize("target", &mut source, &mut guest, Direction::HostToVm)
        .unwrap();
    assert_eq!(source.reads, [path("a"), path("b"), path("b")]);
}

#[test]
fn fresh_plan_narrows_pins_and_rebinds_their_identity_and_generation() {
    let root = tempfile::tempdir().unwrap();
    let mut coordinator = open(root.path());
    coordinator
        .ensure_source_identity(Some("producer"), false)
        .unwrap();
    let mut source = producer();
    let mut guest = consumer();
    assert_budget(
        &coordinator
            .synchronize("target", &mut source, &mut guest, Direction::HostToVm)
            .unwrap_err(),
    );
    guest.inner.identity = Some("replacement".into());
    coordinator.set_binding_generation("target", 7);
    source.read_failure = Some(Failure::Budget);
    assert_budget(
        &coordinator
            .synchronize("target", &mut source, &mut guest, Direction::HostToVm)
            .unwrap_err(),
    );
    let stored = journal(root.path());
    let pins = &stored["staging"]["target"];
    assert_eq!(pins["source_identity"], "producer");
    assert_eq!(pins["guest_identity"], "replacement");
    assert_eq!(pins["generation"], 7);
    assert_eq!(pins["digests"].as_array().unwrap().len(), 1);
    assert!(guest.inner.manifest.is_empty());

    source.inner.write("a", b"new alpha");
    source.read_failure = Some(Failure::Budget);
    assert_budget(
        &coordinator
            .synchronize("target", &mut source, &mut guest, Direction::HostToVm)
            .unwrap_err(),
    );
    assert!(!object(root.path(), b"alpha").exists());
    assert_eq!(
        std::fs::read(object(root.path(), b"new alpha")).unwrap(),
        b"new alpha"
    );
    assert_eq!(
        journal(root.path())["staging"]["target"]["digests"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    coordinator
        .synchronize("target", &mut source, &mut guest, Direction::HostToVm)
        .unwrap();
    assert_eq!(guest.inner.content("a"), Some(b"new alpha".as_slice()));
}

#[test]
fn missing_retained_content_is_recaptured_but_corruption_is_rejected() {
    for packed in [false, true] {
        for missing in [true, false] {
            let root = tempfile::tempdir().unwrap();
            let mut coordinator = open_storage(root.path(), packed);
            let mut source = producer();
            let mut guest = consumer();
            assert_budget(
                &coordinator
                    .synchronize("target", &mut source, &mut guest, Direction::HostToVm)
                    .unwrap_err(),
            );
            drop(coordinator);
            let retained = if packed {
                std::fs::read_dir(root.path().join("objects"))
                    .unwrap()
                    .map(|entry| entry.unwrap().path())
                    .find(|path| path.extension().is_some_and(|suffix| suffix == "pack"))
                    .unwrap()
            } else {
                object(root.path(), b"alpha")
            };
            if missing {
                std::fs::remove_file(&retained).unwrap();
            } else if packed {
                let mut bytes = std::fs::read(&retained).unwrap();
                bytes[32] ^= 1;
                std::fs::write(&retained, bytes).unwrap();
            } else {
                std::fs::write(&retained, b"wrong").unwrap();
            }
            let mut coordinator = open_storage(root.path(), packed);
            let result =
                coordinator.synchronize("target", &mut source, &mut guest, Direction::HostToVm);
            if missing {
                result.unwrap();
                assert_eq!(source.reads, [path("a"), path("b"), path("a"), path("b")]);
                assert_eq!(guest.inner.content("a"), Some(b"alpha".as_slice()));
            } else {
                assert!(result.unwrap_err().to_string().contains("digest mismatch"));
                assert!(guest.inner.manifest.is_empty());
                assert_eq!(
                    std::fs::read_dir(root.path().join("objects"))
                        .unwrap()
                        .count(),
                    0
                );
            }
        }
    }
}

#[test]
fn hard_failures_clear_only_their_attachments_staging_work() {
    for failure in [
        Failure::Canceled,
        Failure::Denied,
        Failure::Timeout,
        Failure::Hard,
    ] {
        let root = tempfile::tempdir().unwrap();
        let mut coordinator = open(root.path());
        let mut source = producer();
        let mut other = FaultEndpoint::new(Memory::with_identity("other"));
        assert_budget(
            &coordinator
                .synchronize("other", &mut source, &mut other, Direction::HostToVm)
                .unwrap_err(),
        );
        source.read_failure = Some(Failure::Budget);
        let mut guest = consumer();
        assert_budget(
            &coordinator
                .synchronize("target", &mut source, &mut guest, Direction::HostToVm)
                .unwrap_err(),
        );
        source.read_failure = Some(failure);
        let error = coordinator
            .synchronize("target", &mut source, &mut guest, Direction::HostToVm)
            .unwrap_err();
        assert_ne!(
            work_interruption_kind(&error),
            Some(WorkInterruption::BudgetExhausted)
        );
        let stored = journal(root.path());
        assert!(stored["staging"].get("target").is_none());
        assert_eq!(
            stored["staging"]["other"]["digests"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            std::fs::read(object(root.path(), b"alpha")).unwrap(),
            b"alpha"
        );
        assert!(guest.inner.manifest.is_empty());
        assert!(other.inner.manifest.is_empty());
    }
}

#[test]
fn failed_budget_publication_does_not_retire_the_active_plan() {
    let root = tempfile::tempdir().unwrap();
    let mut coordinator = open(root.path());
    let mut source = producer();
    source.read_failure = Some(Failure::Unpublish(root.path().into()));
    let mut guest = consumer();
    let error = coordinator
        .synchronize("target", &mut source, &mut guest, Direction::HostToVm)
        .unwrap_err();
    assert_eq!(work_interruption_kind(&error), None);
    assert_eq!(
        journal(root.path())["staging"]["target"]["digests"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
    assert!(root.path().join("progress/active.json").is_file());
    assert!(guest.inner.manifest.is_empty());
    assert!(!root.path().join("transfer.next").exists());
    std::fs::rename(root.path().join("unavailable"), root.path().join("objects")).unwrap();
    drop(coordinator);
    let mut coordinator = open(root.path());
    coordinator
        .synchronize("target", &mut source, &mut guest, Direction::HostToVm)
        .unwrap();
    assert_eq!(guest.inner.content("a"), Some(b"alpha".as_slice()));
    assert_eq!(guest.inner.content("b"), Some(b"bravo".as_slice()));
}

#[test]
fn apply_budget_expiry_settles_accepted_prefix_and_retains_remaining_capture() {
    let root = tempfile::tempdir().unwrap();
    let mut coordinator = open(root.path());
    let mut source = producer();
    source.read_failure = None;
    let mut guest = consumer();
    guest.apply_failure = Some(Failure::Budget);
    assert_budget(
        &coordinator
            .synchronize("target", &mut source, &mut guest, Direction::HostToVm)
            .unwrap_err(),
    );
    assert_eq!(guest.inner.content("a"), Some(b"alpha".as_slice()));
    assert!(!guest.inner.has("b"));
    assert_eq!(
        journal(root.path())["staging"]["target"]["digests"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    drop(coordinator);
    let mut coordinator = open(root.path());
    coordinator
        .synchronize("target", &mut source, &mut guest, Direction::HostToVm)
        .unwrap();
    assert_eq!(source.reads, [path("a"), path("b")]);
    assert_eq!(guest.inner.content("a"), Some(b"alpha".as_slice()));
    assert_eq!(guest.inner.content("b"), Some(b"bravo".as_slice()));
}
