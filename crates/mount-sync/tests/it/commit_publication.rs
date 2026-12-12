use crate::common;
use crate::common::Memory;
use firemage_mount_sync::{Coordinator, Endpoint};
use firemage_mount_types::{
    ConflictPolicy, Direction, Entry, EntryKind, Limits, Manifest, RelativePath,
};
use sha2::{Digest, Sha256};
use std::{
    io::{self, Read, Write},
    path::PathBuf,
};

struct BlockBaseline {
    inner: Memory,
    path: Option<PathBuf>,
}
impl Endpoint for BlockBaseline {
    fn tree_identity(&self) -> Option<&str> {
        self.inner.tree_identity()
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
        self.inner.read(path, expected, output)
    }
    fn apply(
        &mut self,
        path: &RelativePath,
        expected: Option<&Entry>,
        desired: &Entry,
        input: &mut dyn Read,
    ) -> io::Result<Entry> {
        let applied = self.inner.apply(path, expected, desired, input)?;
        if let Some(path) = self.path.take() {
            std::fs::create_dir(path)?;
        }
        Ok(applied)
    }
    fn remove(&mut self, path: &RelativePath, expected: &Entry) -> io::Result<()> {
        self.inner.remove(path, expected)
    }
}

#[test]
fn failed_full_capture_baseline_publication_retains_content_until_reopen_and_commit() {
    let root = tempfile::tempdir().unwrap();
    let open = || {
        Coordinator::open(
            root.path(),
            Limits {
                max_file_bytes: 4 * 1024 * 1024,
                max_total_bytes: 4 * 1024 * 1024,
                ..Limits::default()
            },
            ConflictPolicy::HostWins,
        )
        .unwrap()
    };
    let mut coordinator = open();
    let baseline = root
        .path()
        .join("baselines")
        .join(format!("{}.json", hex::encode(Sha256::digest(b"vm"))));
    let mut source = Memory::with_identity("source").file("file", b"captured content");
    source.manifest.insert(
        common::path("link"),
        Entry {
            kind: EntryKind::Symlink {
                target: b"file".to_vec(),
            },
            ..common::file_entry(b"")
        },
    );
    let mut guest = BlockBaseline {
        inner: Memory::with_identity("guest"),
        path: Some(baseline.clone()),
    };
    assert!(
        coordinator
            .synchronize("vm", &mut source, &mut guest, Direction::HostToVm)
            .is_err()
    );
    assert!(baseline.is_dir());
    assert_eq!(
        guest.inner.content("file"),
        Some(b"captured content".as_slice())
    );
    let object = root
        .path()
        .join("objects")
        .join(hex::encode(Sha256::digest(b"captured content")));
    assert_eq!(std::fs::read(&object).unwrap(), b"captured content");
    drop(coordinator);
    std::fs::remove_dir(&baseline).unwrap();

    let mut coordinator = open();
    assert_eq!(std::fs::read(&object).unwrap(), b"captured content");
    coordinator
        .synchronize("vm", &mut source, &mut guest, Direction::HostToVm)
        .unwrap();
    assert!(baseline.is_file());
    assert_eq!(guest.inner.manifest, source.manifest);
    assert!(!object.exists());
    let journal: serde_json::Value =
        serde_json::from_slice(&std::fs::read(root.path().join("journal.json")).unwrap()).unwrap();
    assert!(journal["staging"].as_object().unwrap().is_empty());
    drop(coordinator);
    let mut coordinator = open();
    coordinator
        .synchronize("vm", &mut source, &mut guest, Direction::HostToVm)
        .unwrap();
    assert_eq!(
        guest.inner.content("file"),
        Some(b"captured content".as_slice())
    );
}
