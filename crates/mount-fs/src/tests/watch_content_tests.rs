use super::*;

#[test]
fn consumed_events_still_invalidate_the_next_scan() {
    let root = tempfile::tempdir().unwrap();
    let directory: OwnedFd = std::fs::File::open(root.path()).unwrap().into();
    let mut watcher = Watcher::new(&directory);
    assert!(watcher.begin_scan());
    watcher.directory(b"", &directory);
    watcher.finish_scan(false);
    assert!(!watcher.begin_scan());
    watcher.directory(b"", &directory);
    watcher.finish_scan(false);

    std::fs::write(root.path().join("file"), b"data").unwrap();
    assert!(watcher.is_dirty().unwrap());
    assert!(watcher.is_dirty().unwrap());
    assert!(watcher.begin_scan());
}

#[test]
fn idle_metadata_scan_does_not_postpone_the_content_audit() {
    let root = tempfile::tempdir().unwrap();
    let directory: OwnedFd = std::fs::File::open(root.path()).unwrap().into();
    let mut watcher = Watcher::new(&directory);
    watcher.begin_scan();
    watcher.directory(b"", &directory);
    watcher.finish_scan(false);
    assert!(!watcher.begin_scan());
    watcher.directory(b"", &directory);
    watcher.last_scan = Instant::now() - Duration::from_secs(31);
    watcher.finish_scan(false);
    assert!(watcher.is_dirty().unwrap());
    assert!(watcher.begin_scan());
}

#[test]
fn slow_content_scan_starts_a_new_audit_interval_when_it_finishes() {
    let root = tempfile::tempdir().unwrap();
    let directory: OwnedFd = std::fs::File::open(root.path()).unwrap().into();
    let mut watcher = Watcher::new(&directory);
    assert!(watcher.begin_scan());
    watcher.directory(b"", &directory);
    watcher.last_scan = Instant::now() - Duration::from_secs(31);
    watcher.finish_scan(false);
    assert!(!watcher.is_dirty().unwrap());
    assert!(!watcher.begin_scan());
}

#[test]
fn content_scan_preserves_events_and_skipped_changes() {
    for has_skips in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let directory: OwnedFd = std::fs::File::open(root.path()).unwrap().into();
        let mut watcher = Watcher::new(&directory);
        assert!(watcher.begin_scan());
        watcher.directory(b"", &directory);
        let previous = Instant::now() - Duration::from_secs(31);
        watcher.last_scan = previous;
        if !has_skips {
            std::fs::write(root.path().join("file"), b"data").unwrap();
        }
        watcher.finish_scan(has_skips);
        assert_eq!(watcher.last_scan, previous);
        assert!(watcher.is_dirty().unwrap());
        assert!(watcher.begin_scan());
    }
}
