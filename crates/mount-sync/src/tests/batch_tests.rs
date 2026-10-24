use super::*;
use crate::{BatchOutcome, FilteredEndpoint};
use firemage_mount_types::Manifest;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

fn entry(name: &str) -> BatchEntry {
    BatchEntry {
        path: RelativePath::new(name.as_bytes()).unwrap(),
        desired: Entry {
            kind: EntryKind::File {
                size: 1,
                digest: [0; 32],
            },
            mode: 0o644,
            modified_ns: None,
            xattrs: Default::default(),
            hardlink: None,
        },
    }
}

#[test]
fn rejects_invalid_batch_shapes_and_bounds_before_any_endpoint_effect() {
    for entries in [
        vec![],
        vec![entry("same"); 2],
        vec![entry("a/one"), entry("b/two")],
        (0..33).map(|i| entry(&format!("f{i}"))).collect(),
    ] {
        assert!(ensure_batch(&entries, MAX_BATCH_BYTES).is_err());
    }
    let mut bad = entry("file");
    bad.desired.kind = EntryKind::Directory;
    assert!(ensure_batch(&[bad], MAX_BATCH_BYTES).is_err());
    let mut bad = entry("file");
    bad.desired.hardlink = Some(RelativePath::new(b"leader").unwrap());
    assert!(ensure_batch(&[bad], MAX_BATCH_BYTES).is_err());
    let mut large = entry("file");
    large.desired.kind = EntryKind::File {
        size: MAX_BATCH_BYTES,
        digest: [0; 32],
    };
    assert!(ensure_batch(&[large.clone()], MAX_BATCH_BYTES).is_ok());
    assert!(ensure_batch(&[large, entry("next")], MAX_BATCH_BYTES).is_err());
    assert!(ensure_batch(&[entry("file")], 0).is_err());
    let large_names: Vec<_> = (0..32)
        .map(|i| entry(&format!("{i:02}{}", "a".repeat(240))))
        .collect();
    // Xattr metadata is valid per entry but must also fit the batch control envelope.
    let mut large_metadata = large_names;
    for entry in &mut large_metadata {
        entry
            .desired
            .xattrs
            .insert("user.batch".into(), vec![42; 2048]);
    }
    assert!(ensure_batch(&large_metadata, MAX_BATCH_BYTES).is_err());
}

struct Forwarded(Arc<AtomicUsize>);
impl Endpoint for Forwarded {
    fn scan(&mut self) -> io::Result<Manifest> {
        unreachable!()
    }
    fn read(&mut self, _: &RelativePath, _: &Entry, _: &mut dyn Write) -> io::Result<()> {
        unreachable!()
    }
    fn apply(
        &mut self,
        _: &RelativePath,
        _: Option<&Entry>,
        _: &Entry,
        _: &mut dyn Read,
    ) -> io::Result<Entry> {
        panic!("batch was degraded by wrapper")
    }
    fn remove(&mut self, _: &RelativePath, _: &Entry) -> io::Result<()> {
        unreachable!()
    }
    fn apply_batch(
        &mut self,
        entries: &[BatchEntry],
        _: &mut dyn BatchInput,
    ) -> io::Result<BatchOutcome> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(BatchOutcome {
            entries: entries.iter().map(|entry| entry.desired.clone()).collect(),
            parent_flushes: Some(1),
        })
    }
}
struct NoInput;
impl BatchInput for NoInput {
    fn with_reader(
        &mut self,
        _: usize,
        _: &mut dyn FnMut(&mut dyn Read) -> io::Result<Entry>,
    ) -> io::Result<Entry> {
        unreachable!()
    }
}
#[test]
fn boxed_and_filtered_wrappers_preserve_batch_and_prevalidate_all_paths() {
    let calls = Arc::new(AtomicUsize::new(0));
    let inner: Box<dyn Endpoint> = Box::new(Forwarded(calls.clone()));
    let mut filtered = FilteredEndpoint::new(inner, &["secret".into()]).unwrap();
    assert!(
        filtered
            .apply_batch(&[entry("first"), entry("secret")], &mut NoInput)
            .is_err()
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    let outcome = filtered
        .apply_batch(&[entry("first"), entry("second")], &mut NoInput)
        .unwrap();
    assert_eq!(outcome.parent_flushes, Some(1));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}
