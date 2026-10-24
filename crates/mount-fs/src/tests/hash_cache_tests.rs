use super::*;
use firemage_mount_sync::{Endpoint, OperationContext};
use firemage_mount_types::{Limits, Permissions};

fn fixture() -> (
    tempfile::TempDir,
    FilesystemEndpoint,
    OperationContext,
    RelativePath,
) {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("file"), b"data").unwrap();
    let limits = Limits::default();
    let context = OperationContext::new(&limits, None).unwrap();
    let mut endpoint =
        FilesystemEndpoint::open(root.path(), limits, Permissions::default()).unwrap();
    endpoint.set_operation_context(Some(context.clone()));
    (root, endpoint, context, RelativePath::new(b"file").unwrap())
}

// Give the old digest the current metadata to model indistinguishable same-tick writes.
fn same_stamp(endpoint: &FilesystemEndpoint, path: &RelativePath) -> libc::stat {
    let stat = sys::stat_at(endpoint.root.as_raw_fd(), path.as_bytes()).unwrap();
    endpoint.hashes.borrow_mut().0.get_mut(path).unwrap().0 = stat;
    stat
}

#[test]
fn watcher_invalidates_matching_metadata_after_status_consumes_events() {
    let (root, mut endpoint, context, path) = fixture();
    let first = endpoint.scan().unwrap();
    let hashed = context.activity().unwrap().bytes_hashed;
    assert_eq!(hashed, 4);
    assert_eq!(endpoint.scan_cached().unwrap(), first);
    assert_eq!(context.activity().unwrap().bytes_hashed, hashed);

    std::fs::write(root.path().join("file"), b"evil").unwrap();
    same_stamp(&endpoint, &path);
    assert!(endpoint.is_dirty().unwrap());
    assert!(endpoint.is_dirty().unwrap());
    let second = endpoint.scan().unwrap();
    assert_ne!(second[&path].kind, first[&path].kind);
    assert_eq!(context.activity().unwrap().bytes_hashed, 8);
    assert_eq!(endpoint.scan_cached().unwrap(), second);
    assert_eq!(context.activity().unwrap().bytes_hashed, 8);
}

#[test]
fn missing_watcher_cannot_authorize_digest_reuse() {
    let (root, mut endpoint, _, path) = fixture();
    let first = endpoint.scan().unwrap();
    std::fs::write(root.path().join("file"), b"evil").unwrap();
    same_stamp(&endpoint, &path);
    endpoint.watcher = None;
    let second = endpoint.scan().unwrap();
    assert_ne!(second[&path].kind, first[&path].kind);
}

#[test]
fn mutation_guard_rehashes_even_before_a_watcher_poll() {
    let (root, mut endpoint, _, path) = fixture();
    let mut expected = endpoint.scan().unwrap().remove(&path).unwrap();
    std::fs::write(root.path().join("file"), b"evil").unwrap();
    let stat = same_stamp(&endpoint, &path);
    expected.modified_ns = Some(stat.st_mtime * 1_000_000_000 + stat.st_mtime_nsec);
    let error = endpoint.remove(&path, &expected).unwrap_err();
    assert!(firemage_mount_sync::is_changed(&error));
    assert_eq!(std::fs::read(root.path().join("file")).unwrap(), b"evil");
}

#[test]
fn rejected_final_scan_report_keeps_content_invalidated_for_retry() {
    let (_root, mut endpoint, context, path) = fixture();
    let error = endpoint
        .scan_with_work(false, &mut |_| {
            if context.activity()?.bytes_hashed > 0 {
                Err(io::Error::other("scan report rejected"))
            } else {
                Ok(())
            }
        })
        .unwrap_err();
    assert_eq!(error.to_string(), "scan report rejected");
    assert_eq!(context.activity().unwrap().bytes_hashed, 4);
    assert!(endpoint.is_dirty().unwrap());
    assert!(endpoint.scan().unwrap().contains_key(&path));
    assert_eq!(context.activity().unwrap().bytes_hashed, 8);
    assert!(!endpoint.is_dirty().unwrap());
}
