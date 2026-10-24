use super::*;

#[test]
fn clean_watches_still_require_periodic_audits() {
    let root = tempfile::tempdir().unwrap();
    let directory: OwnedFd = std::fs::File::open(root.path()).unwrap().into();
    let mut watcher = Watcher::new(&directory);
    watcher.begin_scan();
    watcher.directory(b"", &directory);
    watcher.finish_scan(false);
    assert!(!watcher.is_dirty().unwrap());
    watcher.last_scan = Instant::now() - Duration::from_secs(31);
    assert!(watcher.is_dirty().unwrap());
}
